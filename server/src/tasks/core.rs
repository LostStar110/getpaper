//! Task lifecycle services: CRUD, assignment, decomposition, transitions, progress, comments,
//! reviews, dependencies, archive/delete and history.

use std::collections::HashSet;

use chrono::Utc;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{Postgres, QueryBuilder, Row, Transaction};
use uuid::Uuid;

use super::*;

// ---------------------------------------------------------------------------
// small helpers
// ---------------------------------------------------------------------------

fn short(s: &str, n: usize) -> String {
    let v: String = s.chars().take(n).collect();
    if s.chars().count() > n {
        format!("{v}…")
    } else {
        v
    }
}

fn jval_str(v: &Option<String>) -> Value {
    match v {
        Some(s) => json!(s),
        None => Value::Null,
    }
}

fn jval_date(v: &Option<NaiveDate>) -> Value {
    match v {
        Some(d) => json!(d.format("%Y-%m-%d").to_string()),
        None => Value::Null,
    }
}

async fn ensure_ext_no_free<'e, E: PgExecutor<'e>>(exec: E, team: Uuid, ext: &str, exclude: Option<Uuid>) -> ApiResult<()> {
    let (exists,): (bool,) = sqlx::query_as(
        "SELECT EXISTS(SELECT 1 FROM tm_tasks WHERE team_id = $1 AND upper(external_no) = upper($2) AND ($3::uuid IS NULL OR id <> $3))",
    )
    .bind(team)
    .bind(ext)
    .bind(exclude)
    .fetch_one(exec)
    .await?;
    if exists {
        return Err(validation(format!("外部编号已存在：{ext}")));
    }
    Ok(())
}

async fn cycle_if_depends(exec: &mut sqlx::PgConnection, task_id: Uuid, depends_on_id: Uuid) -> ApiResult<bool> {
    // adding task -> depends_on creates a cycle when depends_on already depends (transitively) on task
    let (cycle,): (bool,) = sqlx::query_as(
        "WITH RECURSIVE chain AS ( \
           SELECT depends_on_id FROM tm_task_dependencies WHERE task_id = $1 \
           UNION \
           SELECT d.depends_on_id FROM tm_task_dependencies d JOIN chain c ON d.task_id = c.depends_on_id \
         ) SELECT EXISTS(SELECT 1 FROM chain WHERE depends_on_id = $2)",
    )
    .bind(depends_on_id)
    .bind(task_id)
    .fetch_one(exec)
    .await?;
    Ok(cycle)
}

pub async fn incomplete_dependencies<'e, E: PgExecutor<'e>>(exec: E, task_id: Uuid) -> ApiResult<Vec<(String, String, String)>> {
    let rows: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT d.task_no, d.title, d.status FROM tm_task_dependencies x JOIN tm_tasks d ON d.id = x.depends_on_id \
         WHERE x.task_id = $1 AND d.deleted_at IS NULL AND d.status <> 'completed' ORDER BY d.task_no",
    )
    .bind(task_id)
    .fetch_all(exec)
    .await?;
    Ok(rows)
}

async fn ensure_dependencies_done(exec: &mut sqlx::PgConnection, task_id: Uuid) -> ApiResult<()> {
    let blockers = incomplete_dependencies(&mut *exec, task_id).await?;
    if !blockers.is_empty() {
        let list: Vec<String> = blockers
            .iter()
            .map(|(no, title, status)| format!("{}（{}，{}）", no, title, status_label(status)))
            .collect();
        return Err(dependency_error(format!("存在未完成的前置任务，无法开始/恢复：{}", list.join("；"))));
    }
    Ok(())
}

async fn parent_chain_contains(exec: &mut sqlx::PgConnection, start_parent: Option<Uuid>, needle: Uuid) -> ApiResult<bool> {
    let (found,): (bool,) = sqlx::query_as(
        "WITH RECURSIVE chain AS ( \
           SELECT id, parent_id FROM tm_tasks WHERE id = $1 \
           UNION ALL \
           SELECT t.id, t.parent_id FROM tm_tasks t JOIN chain c ON t.id = c.parent_id \
         ) SELECT EXISTS(SELECT 1 FROM chain WHERE id = $2)",
    )
    .bind(start_parent)
    .bind(needle)
    .fetch_one(exec)
    .await?;
    Ok(found)
}

async fn replace_collaborators(tx: &mut Transaction<'_, Postgres>, task_id: Uuid, actor: Uuid, ids: &[Uuid]) -> ApiResult<()> {
    sqlx::query("DELETE FROM tm_task_collaborators WHERE task_id = $1").bind(task_id).execute(&mut **tx).await?;
    for uid in ids {
        sqlx::query("INSERT INTO tm_task_collaborators (task_id, user_id, added_by) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING")
            .bind(task_id)
            .bind(uid)
            .bind(actor)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

async fn collaborator_ids(pool: &PgPool, task_id: Uuid) -> ApiResult<HashSet<Uuid>> {
    let rows: Vec<(Uuid,)> = sqlx::query_as("SELECT user_id FROM tm_task_collaborators WHERE task_id = $1")
        .bind(task_id)
        .fetch_all(pool)
        .await?;
    Ok(rows.into_iter().map(|r| r.0).collect())
}

async fn resolve_user_list(team: Uuid, me: Uuid, pool: &PgPool, refs: &[String], exclude: Option<Uuid>) -> ApiResult<Vec<Uuid>> {
    let mut out = vec![];
    let mut seen = HashSet::new();
    for r in refs {
        let t = r.trim();
        if t.is_empty() {
            continue;
        }
        let uid = resolve_user(pool, team, me, t).await?;
        if Some(uid) == exclude {
            continue;
        }
        if seen.insert(uid) {
            out.push(uid);
        }
    }
    Ok(out)
}

/// Fields for creating a task row (shared by create and decompose).
struct NewTaskFields {
    title: String,
    task_type: String,
    description: String,
    business_rules: String,
    acceptance_criteria: String,
    delivery_requirements: String,
    priority: String,
    assignee_id: Option<Uuid>,
    reviewer_id: Option<Uuid>,
    planned_start_at: Option<NaiveDate>,
    planned_end_at: Option<NaiveDate>,
    external_no: Option<String>,
    parent_id: Option<Uuid>,
}

async fn insert_task_tx(
    tx: &mut Transaction<'_, Postgres>,
    auth: &Auth,
    team: Uuid,
    project: &ProjectRow,
    f: NewTaskFields,
) -> ApiResult<TaskRow> {
    let title = f.title.trim().to_string();
    if title.is_empty() {
        return Err(validation("任务名称 title 不能为空"));
    }
    check_choice(&f.task_type, TASK_TYPES, "type")?;
    check_choice(&f.priority, PRIORITIES, "priority")?;
    if let (Some(s), Some(e)) = (f.planned_start_at, f.planned_end_at) {
        if e < s {
            return Err(validation("计划完成时间不能早于计划开始时间"));
        }
    }
    if let Some(r) = f.reviewer_id {
        if f.assignee_id == Some(r) {
            return Err(validation("任务负责人不能同时担任验收人"));
        }
    }
    let ext = f.external_no.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    if let Some(e) = &ext {
        ensure_ext_no_free(&mut **tx, team, e, None).await?;
    }
    let seq: i32 = sqlx::query_scalar("UPDATE tm_projects SET task_seq = task_seq + 1 WHERE id = $1 RETURNING task_seq")
        .bind(project.id)
        .fetch_one(&mut **tx)
        .await?;
    let task_no = format!("{}-{:04}", project.key, seq);
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO tm_tasks (id, team_id, project_id, task_no, external_no, title, task_type, description, business_rules, \
           acceptance_criteria, delivery_requirements, status, priority, progress, parent_id, created_by, assignee_id, reviewer_id, \
           planned_start_at, planned_end_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, 0, $14, $15, $16, $17, $18, $19)",
    )
    .bind(id)
    .bind(team)
    .bind(project.id)
    .bind(&task_no)
    .bind(&ext)
    .bind(&title)
    .bind(&f.task_type)
    .bind(&f.description)
    .bind(&f.business_rules)
    .bind(&f.acceptance_criteria)
    .bind(&f.delivery_requirements)
    .bind(if f.assignee_id.is_some() { "pending" } else { "unassigned" })
    .bind(&f.priority)
    .bind(f.parent_id)
    .bind(auth.user.id)
    .bind(f.assignee_id)
    .bind(f.reviewer_id)
    .bind(f.planned_start_at)
    .bind(f.planned_end_at)
    .execute(&mut **tx)
    .await
    .map_err(|e| {
        if e.as_database_error().and_then(|d| d.code()).as_deref() == Some("23505") {
            validation("任务编号或外部编号已存在")
        } else {
            ApiError::from(e)
        }
    })?;
    load_task(&mut **tx, team, &id.to_string(), false).await
}

// ---------------------------------------------------------------------------
// task_list
// ---------------------------------------------------------------------------

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ListReq {
    project_id: Option<String>,
    project: Option<String>,
    status: Option<String>,
    priority: Option<String>,
    #[serde(rename = "type")]
    task_type: Option<String>,
    assignee_id: Option<String>,
    creator_id: Option<String>,
    reviewer_id: Option<String>,
    collaborator_id: Option<String>,
    participant_id: Option<String>,
    search: Option<String>,
    query: Option<String>,
    parent_id: Option<String>,
    top_level: Option<bool>,
    due_from: Option<String>,
    due_to: Option<String>,
    include_archived: Option<bool>,
    page: Option<i64>,
    page_size: Option<i64>,
    sort: Option<String>,
    direction: Option<String>,
}

pub async fn task_list(st: &AppState, auth: &Auth, args: Value) -> ApiResult<Value> {
    let team = auth.team()?;
    let me = auth.user.id;
    let req: ListReq = parse_req(args)?;

    let page = req.page.unwrap_or(1).max(1);
    let page_size = req.page_size.unwrap_or(20).clamp(1, 200);
    let offset = (page - 1) * page_size;

    let mut qb: QueryBuilder<Postgres> = QueryBuilder::new("WITH base AS (");
    qb.push(SUMMARY_SELECT);
    qb.push(" WHERE $1 = ");
    qb.push_bind(me); // $1 = caller
    qb.push(" AND t.team_id = ");
    qb.push_bind(team);
    qb.push(" AND t.deleted_at IS NULL");
    if !req.include_archived.unwrap_or(false) {
        qb.push(" AND t.archived_at IS NULL");
    }
    if let Some(pref) = req.project_id.as_deref().or(req.project.as_deref()).map(str::trim).filter(|s| !s.is_empty()) {
        let p = load_project(&st.db, team, pref).await?;
        qb.push(" AND t.project_id = ").push_bind(p.id);
    }
    if let Some(sv) = req.status.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        check_choice(sv, STATUSES, "status")?;
        qb.push(" AND t.status = ").push_bind(sv.to_string());
    }
    if let Some(pv) = req.priority.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        check_choice(pv, PRIORITIES, "priority")?;
        qb.push(" AND t.priority = ").push_bind(pv.to_string());
    }
    if let Some(tv) = req.task_type.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        check_choice(tv, TASK_TYPES, "type")?;
        qb.push(" AND t.task_type = ").push_bind(tv.to_string());
    }
    for (val, kind) in [
        (&req.assignee_id, "assignee"),
        (&req.creator_id, "creator"),
        (&req.reviewer_id, "reviewer"),
        (&req.collaborator_id, "collab"),
        (&req.participant_id, "participant"),
    ] {
        if let Some(rv) = val.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let uid = resolve_user(&st.db, team, me, rv).await?;
            match kind {
                "assignee" => {
                    qb.push(" AND t.assignee_id = ").push_bind(uid);
                }
                "creator" => {
                    qb.push(" AND t.created_by = ").push_bind(uid);
                }
                "reviewer" => {
                    qb.push(" AND t.reviewer_id = ").push_bind(uid);
                }
                "collab" => {
                    qb.push(" AND EXISTS(SELECT 1 FROM tm_task_collaborators c WHERE c.task_id = t.id AND c.user_id = ")
                        .push_bind(uid)
                        .push(")");
                }
                _ => {
                    qb.push(" AND EXISTS(SELECT 1 FROM tm_task_participants p WHERE p.task_id = t.id AND p.user_id = ")
                        .push_bind(uid)
                        .push(")");
                }
            }
        }
    }
    if let Some(kw) = req.search.as_deref().or(req.query.as_deref()).map(str::trim).filter(|s| !s.is_empty()) {
        let pat = format!("%{}%", kw.replace('%', "\\%").replace('_', "\\_"));
        qb.push(" AND (t.task_no ILIKE ").push_bind(pat.clone());
        qb.push(" OR t.title ILIKE ").push_bind(pat.clone());
        qb.push(" OR coalesce(t.external_no, '') ILIKE ").push_bind(pat.clone());
        qb.push(" OR t.description ILIKE ").push_bind(pat.clone());
        qb.push(" OR t.business_rules ILIKE ").push_bind(pat.clone());
        qb.push(" OR t.acceptance_criteria ILIKE ").push_bind(pat).push(")");
    }
    let parent_ref = req.parent_id.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if let Some(pr) = parent_ref {
        let p = load_task(&st.db, team, pr, false).await?;
        qb.push(" AND t.parent_id = ").push_bind(p.id);
    } else if req.top_level.unwrap_or(false) {
        qb.push(" AND t.parent_id IS NULL");
    }
    if let Some(df) = req.due_from.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let d = parse_date(df, "dueFrom")?;
        qb.push(" AND t.planned_end_at >= ").push_bind(d);
    }
    if let Some(dt) = req.due_to.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let d = parse_date(dt, "dueTo")?;
        qb.push(" AND t.planned_end_at <= ").push_bind(d);
    }
    let dir = match req.direction.as_deref().map(str::trim).map(str::to_lowercase).as_deref() {
        Some("asc") => "ASC",
        _ => "DESC",
    };
    let order_expr = match req.sort.as_deref().unwrap_or("updatedAt") {
        "createdAt" => "created_at",
        "plannedEndAt" => "planned_end_at",
        "plannedStartAt" => "planned_start_at",
        "taskNo" => "task_no",
        "title" => "title",
        "priority" => "CASE priority WHEN 'urgent' THEN 0 WHEN 'high' THEN 1 WHEN 'medium' THEN 2 ELSE 3 END",
        "status" => "CASE status WHEN 'unassigned' THEN 0 WHEN 'pending' THEN 1 WHEN 'in_progress' THEN 2 WHEN 'paused' THEN 3 WHEN 'pending_review' THEN 4 WHEN 'completed' THEN 5 ELSE 6 END",
        _ => "updated_at",
    };
    qb.push(") SELECT base.*, count(*) OVER() AS total_count FROM base ORDER BY ");
    qb.push(order_expr);
    qb.push(format!(" {dir} NULLS LAST, id ASC"));
    qb.push(" LIMIT ").push_bind(page_size).push(" OFFSET ").push_bind(offset);

    let rows = qb.build().fetch_all(&st.db).await?;
    let total: i64 = rows.first().map(|r| r.get::<i64, _>("total_count")).unwrap_or(0);
    let items: Vec<Value> = rows.iter().map(|r| row_to_summary(auth, r)).collect();
    Ok(json!({
        "items": items,
        "total": total,
        "page": page,
        "pageSize": page_size,
    }))
}

// ---------------------------------------------------------------------------
// task_get
// ---------------------------------------------------------------------------

pub async fn task_get(st: &AppState, auth: &Auth, args: Value) -> ApiResult<Value> {
    let team = auth.team()?;
    let id = args
        .get("id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| validation("缺少任务编号 id"))?;
    let t = load_task(&st.db, team, id, false).await?;
    detail_by_id(st, auth, team, t.id).await
}

// ---------------------------------------------------------------------------
// task_create
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateReq {
    title: Option<String>,
    project: Option<String>,
    project_id: Option<String>,
    #[serde(rename = "type")]
    task_type: Option<String>,
    description: Option<String>,
    business_rules: Option<String>,
    acceptance_criteria: Option<String>,
    delivery_requirements: Option<String>,
    priority: Option<String>,
    assignee_id: Option<String>,
    collaborator_ids: Option<Vec<String>>,
    reviewer_id: Option<String>,
    parent_id: Option<String>,
    planned_start_at: Option<String>,
    planned_end_at: Option<String>,
    depends_on: Option<Vec<String>>,
    external_no: Option<String>,
}

pub async fn task_create(st: &AppState, auth: &Auth, args: Value) -> ApiResult<Value> {
    ensure_writer(auth)?;
    let team = auth.team()?;
    let me = auth.user.id;
    let req: CreateReq = parse_req(args)?;
    let title = req.title.as_deref().map(str::trim).unwrap_or("").to_string();
    if title.is_empty() {
        return Err(validation("任务名称 title 不能为空"));
    }
    let task_type = req.task_type.as_deref().map(str::trim).filter(|s| !s.is_empty()).unwrap_or("feature").to_string();
    let priority = req.priority.as_deref().map(str::trim).filter(|s| !s.is_empty()).unwrap_or("medium").to_string();
    check_choice(&task_type, TASK_TYPES, "type")?;
    check_choice(&priority, PRIORITIES, "priority")?;
    let planned_start = date_value(&req.planned_start_at, "plannedStartAt")?;
    let planned_end = date_value(&req.planned_end_at, "plannedEndAt")?;

    let mut tx = st.db.begin().await?;

    // parent / project resolution
    let parent = match req.parent_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(pr) => {
            let p = load_task(&mut *tx, team, pr, false).await?;
            if p.status == "completed" || p.status == "cancelled" {
                return Err(invalid_transition("已完成或已取消的任务不能新增子任务"));
            }
            if p.archived_at.is_some() {
                return Err(invalid_transition("已归档的任务不能新增子任务"));
            }
            Some(p)
        }
        None => None,
    };
    let project_ref = req.project.as_deref().or(req.project_id.as_deref()).map(str::trim).filter(|s| !s.is_empty());
    let project = match (&parent, project_ref) {
        (Some(p), Some(pref)) => {
            let project = load_project(&mut *tx, team, pref).await?;
            if project.id != p.project_id {
                return Err(validation("子任务必须与父任务属于同一项目"));
            }
            project
        }
        (Some(p), None) => load_project(&mut *tx, team, &p.project_id.to_string()).await?,
        (None, Some(pref)) => load_project(&mut *tx, team, pref).await?,
        (None, None) => return Err(validation("缺少所属项目 project（项目 ID、编号或名称）")),
    };

    let assignee_id = resolve_user_opt(&mut *tx, team, me, &req.assignee_id).await?;
    let reviewer_id = resolve_user_opt(&mut *tx, team, me, &req.reviewer_id).await?;
    if assignee_id.is_some() && assignee_id == reviewer_id {
        return Err(validation("任务负责人不能同时担任验收人"));
    }
    let collab_refs = req.collaborator_ids.clone().unwrap_or_default();
    let collab_ids = resolve_user_list(team, me, &st.db, &collab_refs, None).await?;
    let dep_refs = req.depends_on.clone().unwrap_or_default();
    let mut dep_ids = vec![];
    let mut seen = HashSet::new();
    for dr in &dep_refs {
        let t = dr.trim();
        if t.is_empty() {
            continue;
        }
        let d = load_task(&mut *tx, team, t, false).await?;
        if d.id == Uuid::nil() {
            continue;
        }
        if seen.insert(d.id) {
            dep_ids.push(d);
        }
    }

    let task = insert_task_tx(
        &mut tx,
        auth,
        team,
        &project,
        NewTaskFields {
            title: title.clone(),
            task_type: task_type.clone(),
            description: req.description.unwrap_or_default().trim().to_string(),
            business_rules: req.business_rules.unwrap_or_default().trim().to_string(),
            acceptance_criteria: req.acceptance_criteria.unwrap_or_default().trim().to_string(),
            delivery_requirements: req.delivery_requirements.unwrap_or_default().trim().to_string(),
            priority: priority.clone(),
            assignee_id,
            reviewer_id,
            planned_start_at: planned_start,
            planned_end_at: planned_end,
            external_no: req.external_no.clone(),
            parent_id: parent.as_ref().map(|p| p.id),
        },
    )
    .await?;

    for uid in &collab_ids {
        sqlx::query("INSERT INTO tm_task_collaborators (task_id, user_id, added_by) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING")
            .bind(task.id)
            .bind(uid)
            .bind(me)
            .execute(&mut *tx)
            .await?;
    }
    for d in &dep_ids {
        sqlx::query("INSERT INTO tm_task_dependencies (task_id, depends_on_id, created_by) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING")
            .bind(task.id)
            .bind(d.id)
            .bind(me)
            .execute(&mut *tx)
            .await?;
        add_activity(
            &mut *tx,
            Activity {
                task_id: task.id,
                actor: auth,
                ctx: &ActorCtx::from_auth(auth),
                action: "dependency_added",
                summary: format!("添加前置依赖：{}", task_label(&d.task_no, &d.title)),
                field: Some("dependsOn"),
                old_value: None,
                new_value: Some(json!({ "taskId": d.id, "taskNo": d.task_no })),
                content: None,
                metadata: json!({}),
            },
        )
        .await?;
    }
    let ctx = ActorCtx::from_auth(auth);
    add_activity(
        &mut *tx,
        Activity {
            task_id: task.id,
            actor: auth,
            ctx: &ctx,
            action: "created",
            summary: format!("创建任务 {}：{}", task.task_no, task.title),
            field: None,
            old_value: None,
            new_value: Some(json!({
                "taskNo": task.task_no,
                "title": task.title,
                "type": task_type,
                "priority": priority,
                "projectId": project.id,
                "projectName": project.name,
                "assigneeId": assignee_id,
                "reviewerId": reviewer_id,
                "parentId": parent.as_ref().map(|p| p.id),
                "externalNo": task.external_no,
            })),
            content: None,
            metadata: json!({ "type": task_type, "priority": priority }),
        },
    )
    .await?;

    if let Some(p) = &parent {
        add_activity(
            &mut *tx,
            Activity {
                task_id: p.id,
                actor: auth,
                ctx: &ctx,
                action: "decomposed",
                summary: format!("新增子任务 {}", task_label(&task.task_no, &task.title)),
                field: Some("subtasks"),
                old_value: None,
                new_value: Some(json!({ "taskId": task.id, "taskNo": task.task_no, "title": task.title })),
                content: None,
                metadata: json!({ "parentId": p.id }),
            },
        )
        .await?;
    }

    tx.commit().await?;
    detail_by_id(st, auth, team, task.id).await
}

// ---------------------------------------------------------------------------
// task_update
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateReq {
    id: Option<String>,
    title: Option<String>,
    #[serde(rename = "type")]
    task_type: Option<String>,
    description: Option<String>,
    business_rules: Option<String>,
    acceptance_criteria: Option<String>,
    delivery_requirements: Option<String>,
    priority: Option<String>,
    planned_start_at: Option<String>,
    planned_end_at: Option<String>,
    reviewer_id: Option<String>,
    external_no: Option<String>,
    parent_id: Option<String>,
}

pub async fn task_update(st: &AppState, auth: &Auth, args: Value) -> ApiResult<Value> {
    for k in ["status", "progress", "assigneeId", "assignee", "collaboratorIds", "collaborators"] {
        if args.get(k).is_some_and(|v| !v.is_null()) {
            return Err(validation(format!(
                "请使用专用操作修改 {k}：状态用 task_transition / task_submit_review / task_review，负责人与协作人用 task_assign，进度用 task_update_progress"
            )));
        }
    }
    ensure_writer(auth)?;
    let team = auth.team()?;
    let me = auth.user.id;
    let req: UpdateReq = parse_req(args)?;
    let task_ref = req.id.as_deref().ok_or_else(|| validation("缺少任务编号 id"))?;
    let mut tx = st.db.begin().await?;
    let mut t = load_task(&mut *tx, team, task_ref, true).await?;
    ensure_not_archived(&t)?;
    if !can_edit(auth, &t) {
        return Err(forbidden("没有权限修改该任务（需要是工作区管理员、项目负责人、创建人或负责人）"));
    }
    let ctx = ActorCtx::from_auth(auth);
    let mut changes: Vec<(String, &'static str, Value, Value, String)> = vec![]; // (field, label, old, new, summary)

    if let Some(v) = &req.title {
        let v = v.trim().to_string();
        if v.is_empty() {
            return Err(validation("任务名称不能为空"));
        }
        if v != t.title {
            changes.push(("title".into(), "任务名称", json!(t.title), json!(v), format!("修改任务名称：{} → {}", short(&t.title, 40), short(&v, 40))));
            t.title = v;
        }
    }
    if let Some(v) = &req.task_type {
        let v = v.trim().to_string();
        check_choice(&v, TASK_TYPES, "type")?;
        if v != t.task_type {
            let s = format!("修改任务类型：{} → {}", type_label(&t.task_type), type_label(&v));
            changes.push(("type".into(), "任务类型", json!(t.task_type), json!(v), s));
            t.task_type = v;
        }
    }
    for (val, field, label) in [
        (&req.description, "description", "任务描述"),
        (&req.business_rules, "businessRules", "业务规则"),
        (&req.acceptance_criteria, "acceptanceCriteria", "验收标准"),
        (&req.delivery_requirements, "deliveryRequirements", "交付要求"),
    ] {
        if let Some(v) = val {
            let v = v.trim().to_string();
            let old = match field {
                "description" => t.description.clone(),
                "businessRules" => t.business_rules.clone(),
                "acceptanceCriteria" => t.acceptance_criteria.clone(),
                _ => t.delivery_requirements.clone(),
            };
            if v != old {
                let s = format!("修改{label}：{} → {}", short(&old, 30), short(&v, 30));
                changes.push((field.into(), label, json!(old), json!(v), s));
                match field {
                    "description" => t.description = v,
                    "businessRules" => t.business_rules = v,
                    "acceptanceCriteria" => t.acceptance_criteria = v,
                    _ => t.delivery_requirements = v,
                }
            }
        }
    }
    if let Some(v) = &req.priority {
        let v = v.trim().to_string();
        check_choice(&v, PRIORITIES, "priority")?;
        if v != t.priority {
            let s = format!("修改优先级：{} → {}", priority_label(&t.priority), priority_label(&v));
            changes.push(("priority".into(), "优先级", json!(t.priority), json!(v), s));
            t.priority = v;
        }
    }
    if let Some(patch) = date_patch(&req.planned_start_at, "plannedStartAt")? {
        if patch != t.planned_start_at {
            let s = format!("修改计划开始时间：{} → {}", fmt_opt_date(&t.planned_start_at), fmt_opt_date(&patch));
            changes.push(("plannedStartAt".into(), "计划开始时间", jval_date(&t.planned_start_at), jval_date(&patch), s));
            t.planned_start_at = patch;
        }
    }
    if let Some(patch) = date_patch(&req.planned_end_at, "plannedEndAt")? {
        if patch != t.planned_end_at {
            let s = format!("修改计划完成时间：{} → {}", fmt_opt_date(&t.planned_end_at), fmt_opt_date(&patch));
            changes.push(("plannedEndAt".into(), "计划完成时间", jval_date(&t.planned_end_at), jval_date(&patch), s));
            t.planned_end_at = patch;
        }
    }
    if let (Some(s), Some(e)) = (t.planned_start_at, t.planned_end_at) {
        if e < s {
            return Err(validation("计划完成时间不能早于计划开始时间"));
        }
    }
    if let Some(v) = clearable(&req.reviewer_id) {
        let new_id: Option<Uuid> = match v.as_deref() {
            Some(r) => Some(resolve_user(&mut *tx, team, me, r).await?),
            None => None,
        };
        if new_id == t.assignee_id {
            return Err(validation("任务负责人不能同时担任验收人"));
        }
        if new_id != t.reviewer_id {
            let old_name = user_name(&mut *tx, t.reviewer_id).await;
            let new_name = user_name(&mut *tx, new_id).await;
            let s = format!("修改验收人：{old_name} → {new_name}");
            changes.push(("reviewerId".into(), "验收人", json!(t.reviewer_id), json!(new_id), s));
            t.reviewer_id = new_id;
        }
    }
    if let Some(v) = &req.external_no {
        let new_ext = {
            let s = v.trim();
            if s.is_empty() {
                None
            } else {
                Some(s.to_string())
            }
        };
        if new_ext != t.external_no {
            if let Some(e) = &new_ext {
                ensure_ext_no_free(&mut *tx, team, e, Some(t.id)).await?;
            }
            let s = format!("修改外部编号：{} → {}", t.external_no.as_deref().unwrap_or("无"), new_ext.as_deref().unwrap_or("无"));
            changes.push(("externalNo".into(), "外部编号", jval_str(&t.external_no), jval_str(&new_ext), s));
            t.external_no = new_ext;
        }
    }
    if let Some(v) = clearable(&req.parent_id) {
        let new_parent: Option<Uuid> = match v.as_deref() {
            Some(r) => Some(load_task(&mut *tx, team, r, false).await?.id),
            None => None,
        };
        if new_parent != t.parent_id {
            if let Some(pid) = new_parent {
                if pid == t.id {
                    return Err(validation("任务不能作为自己的子任务"));
                }
                let p = load_task(&mut *tx, team, &pid.to_string(), false).await?;
                if p.project_id != t.project_id {
                    return Err(validation("父任务必须与当前任务属于同一项目"));
                }
                if p.status == "completed" || p.status == "cancelled" {
                    return Err(invalid_transition("已完成或已取消的任务不能作为父任务"));
                }
                if p.archived_at.is_some() {
                    return Err(invalid_transition("已归档的任务不能作为父任务"));
                }
                if pid == t.id || parent_chain_contains(&mut *tx, Some(pid), t.id).await? {
                    return Err(validation("父子任务关系不能形成循环"));
                }
            }
            let s = match (&t.parent_id, &new_parent) {
                (_, Some(p)) => format!("修改父任务为 {p}"),
                (_, None) => "取消父任务关联".to_string(),
            };
            changes.push(("parentId".into(), "父任务", json!(t.parent_id), json!(new_parent), s));
            t.parent_id = new_parent;
        }
    }

    if !changes.is_empty() {
        sqlx::query(
            "UPDATE tm_tasks SET title = $3, task_type = $4, description = $5, business_rules = $6, acceptance_criteria = $7, \
             delivery_requirements = $8, priority = $9, planned_start_at = $10, planned_end_at = $11, reviewer_id = $12, \
             external_no = $13, parent_id = $14, updated_at = now() WHERE team_id = $1 AND id = $2",
        )
        .bind(team)
        .bind(t.id)
        .bind(&t.title)
        .bind(&t.task_type)
        .bind(&t.description)
        .bind(&t.business_rules)
        .bind(&t.acceptance_criteria)
        .bind(&t.delivery_requirements)
        .bind(&t.priority)
        .bind(t.planned_start_at)
        .bind(t.planned_end_at)
        .bind(t.reviewer_id)
        .bind(&t.external_no)
        .bind(t.parent_id)
        .execute(&mut *tx)
        .await?;
        for (field, _label, old, new, summary) in changes {
            add_activity(
                &mut *tx,
                Activity {
                    task_id: t.id,
                    actor: auth,
                    ctx: &ctx,
                    action: "updated",
                    summary,
                    field: Some(&field),
                    old_value: Some(old),
                    new_value: Some(new),
                    content: None,
                    metadata: json!({}),
                },
            )
            .await?;
        }
    }
    tx.commit().await?;
    detail_by_id(st, auth, team, t.id).await
}

fn fmt_opt_date(v: &Option<NaiveDate>) -> String {
    match v {
        Some(d) => d.format("%Y-%m-%d").to_string(),
        None => "无".to_string(),
    }
}

// ---------------------------------------------------------------------------
// task_assign
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AssignReq {
    id: Option<String>,
    assignee_id: Option<String>,
    collaborator_ids: Option<Vec<String>>,
    reviewer_id: Option<String>,
    priority: Option<String>,
    planned_start_at: Option<String>,
    planned_end_at: Option<String>,
    reason: Option<String>,
}

pub async fn task_assign(st: &AppState, auth: &Auth, args: Value) -> ApiResult<Value> {
    ensure_writer(auth)?;
    let team = auth.team()?;
    let me = auth.user.id;
    let req: AssignReq = parse_req(args)?;
    let task_ref = req.id.as_deref().ok_or_else(|| validation("缺少任务编号 id"))?;
    let mut tx = st.db.begin().await?;
    let mut t = load_task(&mut *tx, team, task_ref, true).await?;
    ensure_not_archived(&t)?;
    if !(auth.is_admin() || t.project_owner_id == Some(me) || t.created_by == Some(me)) {
        return Err(forbidden("只有工作区管理员、项目负责人或创建人可以分配任务"));
    }
    if t.status == "completed" || t.status == "cancelled" {
        return Err(invalid_transition("已完成或已取消的任务不能调整分配"));
    }
    let ctx = ActorCtx::from_auth(auth);
    let reason = req.reason.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);

    // assignee
    let mut new_status = t.status.clone();
    let mut new_reason: Option<String> = t.status_reason.clone();
    if let Some(v) = clearable(&req.assignee_id) {
        let new_assignee: Option<Uuid> = match v.as_deref() {
            Some(r) => Some(resolve_user(&mut *tx, team, me, r).await?),
            None => None,
        };
        if new_assignee != t.assignee_id {
            let old_id = t.assignee_id;
            let old_name = user_name(&mut *tx, old_id).await;
            let new_name = user_name(&mut *tx, new_assignee).await;
            match (old_id, new_assignee) {
                (_, None) => {
                    if new_status != "unassigned" && new_status != "pending" {
                        return Err(invalid_transition("进行中、暂停或待验收的任务不能取消负责人，请变更负责人或先取消任务"));
                    }
                    new_status = "unassigned".into();
                    add_activity(
                        &mut *tx,
                        Activity {
                            task_id: t.id,
                            actor: auth,
                            ctx: &ctx,
                            action: "assignee_changed",
                            summary: format!("取消负责人指派（原负责人：{old_name}）"),
                            field: Some("assigneeId"),
                            old_value: Some(json!({ "id": old_id, "name": old_name })),
                            new_value: Some(Value::Null),
                            content: None,
                            metadata: json!({ "reason": reason }),
                        },
                    )
                    .await?;
                }
                (None, Some(_)) => {
                    if new_status != "unassigned" {
                        return Err(invalid_transition("只有待分配的任务可以首次分配负责人"));
                    }
                    new_status = "pending".into();
                    new_reason = None;
                    add_activity(
                        &mut *tx,
                        Activity {
                            task_id: t.id,
                            actor: auth,
                            ctx: &ctx,
                            action: "assigned",
                            summary: format!("分配负责人：{new_name}"),
                            field: Some("assigneeId"),
                            old_value: None,
                            new_value: Some(json!({ "id": new_assignee, "name": new_name })),
                            content: None,
                            metadata: json!({ "reason": reason }),
                        },
                    )
                    .await?;
                }
                (Some(_), Some(_)) => {
                    if new_status == "pending_review" {
                        return Err(invalid_transition("待验收的任务不能变更负责人，请先完成验收或退回"));
                    }
                    add_activity(
                        &mut *tx,
                        Activity {
                            task_id: t.id,
                            actor: auth,
                            ctx: &ctx,
                            action: "assignee_changed",
                            summary: format!("变更负责人：{old_name} → {new_name}"),
                            field: Some("assigneeId"),
                            old_value: Some(json!({ "id": old_id, "name": old_name })),
                            new_value: Some(json!({ "id": new_assignee, "name": new_name })),
                            content: None,
                            metadata: json!({ "reason": reason }),
                        },
                    )
                    .await?;
                }
            }
            t.assignee_id = new_assignee;
        }
    }
    if t.assignee_id.is_some() && t.assignee_id == t.reviewer_id {
        return Err(validation("任务负责人不能同时担任验收人，请更换负责人或验收人"));
    }

    // reviewer
    if let Some(v) = clearable(&req.reviewer_id) {
        let new_reviewer: Option<Uuid> = match v.as_deref() {
            Some(r) => Some(resolve_user(&mut *tx, team, me, r).await?),
            None => None,
        };
        if new_reviewer == t.assignee_id && new_reviewer.is_some() {
            return Err(validation("任务负责人不能同时担任验收人"));
        }
        if new_reviewer != t.reviewer_id {
            let old_name = user_name(&mut *tx, t.reviewer_id).await;
            let new_name = user_name(&mut *tx, new_reviewer).await;
            add_activity(
                &mut *tx,
                Activity {
                    task_id: t.id,
                    actor: auth,
                    ctx: &ctx,
                    action: "reviewer_changed",
                    summary: format!("变更验收人：{old_name} → {new_name}"),
                    field: Some("reviewerId"),
                    old_value: Some(json!({ "id": t.reviewer_id, "name": old_name })),
                    new_value: Some(json!({ "id": new_reviewer, "name": new_name })),
                    content: None,
                    metadata: json!({ "reason": reason }),
                },
            )
            .await?;
            t.reviewer_id = new_reviewer;
        }
    }

    // collaborators (replace when provided)
    if let Some(refs) = &req.collaborator_ids {
        let new_ids = resolve_user_list(team, me, &st.db, refs, None).await?;
        let old_ids = collaborator_ids(&st.db, t.id).await?;
        let added: Vec<Uuid> = new_ids.iter().copied().filter(|u| !old_ids.contains(u)).collect();
        let removed: Vec<Uuid> = old_ids.iter().copied().filter(|u| !new_ids.contains(u)).collect();
        if !added.is_empty() || !removed.is_empty() {
            replace_collaborators(&mut tx, t.id, me, &new_ids).await?;
            let mut names = vec![];
            for u in &new_ids {
                names.push(user_name(&mut *tx, Some(*u)).await);
            }
            add_activity(
                &mut *tx,
                Activity {
                    task_id: t.id,
                    actor: auth,
                    ctx: &ctx,
                    action: "collaborators_changed",
                    summary: format!("调整协作人员：{}", if names.is_empty() { "无".to_string() } else { names.join("、") }),
                    field: Some("collaborators"),
                    old_value: Some(json!(removed)),
                    new_value: Some(json!(added)),
                    content: None,
                    metadata: json!({ "added": added, "removed": removed, "reason": reason }),
                },
            )
            .await?;
        }
    }

    // priority / planned dates
    if let Some(v) = &req.priority {
        let v = v.trim().to_string();
        check_choice(&v, PRIORITIES, "priority")?;
        if v != t.priority {
            let s = format!("修改优先级：{} → {}", priority_label(&t.priority), priority_label(&v));
            add_activity(
                &mut *tx,
                Activity {
                    task_id: t.id,
                    actor: auth,
                    ctx: &ctx,
                    action: "updated",
                    summary: s,
                    field: Some("priority"),
                    old_value: Some(json!(t.priority)),
                    new_value: Some(json!(v)),
                    content: None,
                    metadata: json!({ "reason": reason }),
                },
            )
            .await?;
            t.priority = v;
        }
    }
    if let Some(patch) = date_patch(&req.planned_start_at, "plannedStartAt")? {
        if patch != t.planned_start_at {
            let s = format!("修改计划开始时间：{} → {}", fmt_opt_date(&t.planned_start_at), fmt_opt_date(&patch));
            add_activity(
                &mut *tx,
                Activity {
                    task_id: t.id,
                    actor: auth,
                    ctx: &ctx,
                    action: "updated",
                    summary: s,
                    field: Some("plannedStartAt"),
                    old_value: Some(jval_date(&t.planned_start_at)),
                    new_value: Some(jval_date(&patch)),
                    content: None,
                    metadata: json!({ "reason": reason }),
                },
            )
            .await?;
            t.planned_start_at = patch;
        }
    }
    if let Some(patch) = date_patch(&req.planned_end_at, "plannedEndAt")? {
        if patch != t.planned_end_at {
            let s = format!("修改计划完成时间：{} → {}", fmt_opt_date(&t.planned_end_at), fmt_opt_date(&patch));
            add_activity(
                &mut *tx,
                Activity {
                    task_id: t.id,
                    actor: auth,
                    ctx: &ctx,
                    action: "updated",
                    summary: s,
                    field: Some("plannedEndAt"),
                    old_value: Some(jval_date(&t.planned_end_at)),
                    new_value: Some(jval_date(&patch)),
                    content: None,
                    metadata: json!({ "reason": reason }),
                },
            )
            .await?;
            t.planned_end_at = patch;
        }
    }
    if let (Some(s), Some(e)) = (t.planned_start_at, t.planned_end_at) {
        if e < s {
            return Err(validation("计划完成时间不能早于计划开始时间"));
        }
    }
    t.status = new_status;
    t.status_reason = new_reason;
    sqlx::query(
        "UPDATE tm_tasks SET assignee_id = $3, reviewer_id = $4, priority = $5, planned_start_at = $6, planned_end_at = $7, \
         status = $8, status_reason = $9, updated_at = now() WHERE team_id = $1 AND id = $2",
    )
    .bind(team)
    .bind(t.id)
    .bind(t.assignee_id)
    .bind(t.reviewer_id)
    .bind(&t.priority)
    .bind(t.planned_start_at)
    .bind(t.planned_end_at)
    .bind(&t.status)
    .bind(&t.status_reason)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    detail_by_id(st, auth, team, t.id).await
}

// ---------------------------------------------------------------------------
// task_decompose
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubTaskReq {
    title: Option<String>,
    #[serde(rename = "type")]
    task_type: Option<String>,
    description: Option<String>,
    business_rules: Option<String>,
    acceptance_criteria: Option<String>,
    delivery_requirements: Option<String>,
    priority: Option<String>,
    assignee_id: Option<String>,
    collaborator_ids: Option<Vec<String>>,
    reviewer_id: Option<String>,
    planned_start_at: Option<String>,
    planned_end_at: Option<String>,
    depends_on: Option<Vec<String>>,
    external_no: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DecomposeReq {
    id: Option<String>,
    subtasks: Option<Vec<SubTaskReq>>,
}

pub async fn task_decompose(st: &AppState, auth: &Auth, args: Value) -> ApiResult<Value> {
    ensure_writer(auth)?;
    let team = auth.team()?;
    let me = auth.user.id;
    let req: DecomposeReq = parse_req(args)?;
    let task_ref = req.id.as_deref().ok_or_else(|| validation("缺少父任务编号 id"))?;
    let subtasks = req.subtasks.unwrap_or_default();
    if subtasks.is_empty() {
        return Err(validation("subtasks 至少需要包含一个子任务"));
    }
    if subtasks.len() > 50 {
        return Err(validation("单次拆分最多 50 个子任务"));
    }
    let mut tx = st.db.begin().await?;
    let parent = load_task(&mut *tx, team, task_ref, true).await?;
    ensure_not_archived(&parent)?;
    if parent.status == "completed" || parent.status == "cancelled" {
        return Err(invalid_transition("已完成或已取消的任务不能拆分"));
    }
    if !can_manage(auth, &parent) {
        return Err(forbidden("没有权限拆分该任务（需要是工作区管理员、项目负责人或创建人）"));
    }
    let project = load_project(&mut *tx, team, &parent.project_id.to_string()).await?;
    let ctx = ActorCtx::from_auth(auth);
    let mut created_ids: Vec<Uuid> = vec![];

    for (idx, sub) in subtasks.iter().enumerate() {
        let title = sub.title.as_deref().map(str::trim).unwrap_or("").to_string();
        if title.is_empty() {
            return Err(validation(format!("第 {} 个子任务缺少 title", idx + 1)));
        }
        let tt = sub.task_type.as_deref().map(str::trim).filter(|s| !s.is_empty()).unwrap_or("feature").to_string();
        let pr = sub.priority.as_deref().map(str::trim).filter(|s| !s.is_empty()).unwrap_or("medium").to_string();
        check_choice(&tt, TASK_TYPES, "type")?;
        check_choice(&pr, PRIORITIES, "priority")?;
        let assignee = resolve_user_opt(&mut *tx, team, me, &sub.assignee_id).await?;
        let reviewer = resolve_user_opt(&mut *tx, team, me, &sub.reviewer_id).await?;
        if assignee.is_some() && assignee == reviewer {
            return Err(validation("任务负责人不能同时担任验收人"));
        }
        let t = insert_task_tx(
            &mut tx,
            auth,
            team,
            &project,
            NewTaskFields {
                title: title.clone(),
                task_type: tt.clone(),
                description: sub.description.clone().unwrap_or_default().trim().to_string(),
                business_rules: sub.business_rules.clone().unwrap_or_default().trim().to_string(),
                acceptance_criteria: sub.acceptance_criteria.clone().unwrap_or_default().trim().to_string(),
                delivery_requirements: sub.delivery_requirements.clone().unwrap_or_default().trim().to_string(),
                priority: pr.clone(),
                assignee_id: assignee,
                reviewer_id: reviewer,
                planned_start_at: date_value(&sub.planned_start_at, "plannedStartAt")?,
                planned_end_at: date_value(&sub.planned_end_at, "plannedEndAt")?,
                external_no: sub.external_no.clone(),
                parent_id: Some(parent.id),
            },
        )
        .await?;
        let collab_refs = sub.collaborator_ids.clone().unwrap_or_default();
        for uid in resolve_user_list(team, me, &st.db, &collab_refs, None).await? {
            sqlx::query("INSERT INTO tm_task_collaborators (task_id, user_id, added_by) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING")
                .bind(t.id)
                .bind(uid)
                .bind(me)
                .execute(&mut *tx)
                .await?;
        }
        for dr in sub.depends_on.clone().unwrap_or_default() {
            if dr.trim().is_empty() {
                continue;
            }
            let d = load_task(&mut *tx, team, dr.trim(), false).await?;
            if d.id == t.id {
                continue;
            }
            sqlx::query("INSERT INTO tm_task_dependencies (task_id, depends_on_id, created_by) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING")
                .bind(t.id)
                .bind(d.id)
                .bind(me)
                .execute(&mut *tx)
                .await?;
            add_activity(
                &mut *tx,
                Activity {
                    task_id: t.id,
                    actor: auth,
                    ctx: &ctx,
                    action: "dependency_added",
                    summary: format!("添加前置依赖：{}", task_label(&d.task_no, &d.title)),
                    field: Some("dependsOn"),
                    old_value: None,
                    new_value: Some(json!({ "taskId": d.id, "taskNo": d.task_no })),
                    content: None,
                    metadata: json!({}),
                },
            )
            .await?;
        }
        add_activity(
            &mut *tx,
            Activity {
                task_id: t.id,
                actor: auth,
                ctx: &ctx,
                action: "created",
                summary: format!("创建子任务 {}：{}（父任务 {}）", t.task_no, t.title, parent.task_no),
                field: None,
                old_value: None,
                new_value: Some(json!({
                    "taskNo": t.task_no,
                    "title": t.title,
                    "type": tt,
                    "priority": pr,
                    "parentId": parent.id,
                    "parentTaskNo": parent.task_no,
                })),
                content: None,
                metadata: json!({ "decomposedFrom": parent.id }),
            },
        )
        .await?;
        created_ids.push(t.id);
    }

    let child_labels: Vec<String> = {
        let mut v = vec![];
        for id in &created_ids {
            let r: (String, String) = sqlx::query_as("SELECT task_no, title FROM tm_tasks WHERE id = $1")
                .bind(id)
                .fetch_one(&mut *tx)
                .await?;
            v.push(task_label(&r.0, &r.1));
        }
        v
    };
    add_activity(
        &mut *tx,
        Activity {
            task_id: parent.id,
            actor: auth,
            ctx: &ctx,
            action: "decomposed",
            summary: format!("拆分任务，新增 {} 个子任务：{}", created_ids.len(), child_labels.join("、")),
            field: Some("subtasks"),
            old_value: None,
            new_value: Some(json!(created_ids)),
            content: None,
            metadata: json!({ "subtaskIds": created_ids }),
        },
    )
    .await?;

    tx.commit().await?;
    let parent_detail = detail_by_id(st, auth, team, parent.id).await?;
    let mut created = vec![];
    for id in created_ids {
        created.push(summary_by_id(st, auth, team, id).await?);
    }
    Ok(json!({ "parent": parent_detail, "subtasks": created }))
}

// ---------------------------------------------------------------------------
// task_transition
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TransitionReq {
    id: Option<String>,
    action: Option<String>,
    reason: Option<String>,
}

pub async fn task_transition(st: &AppState, auth: &Auth, args: Value) -> ApiResult<Value> {
    ensure_writer(auth)?;
    let team = auth.team()?;
    let req: TransitionReq = parse_req(args)?;
    let task_ref = req.id.as_deref().ok_or_else(|| validation("缺少任务编号 id"))?;
    let action = req.action.as_deref().map(str::trim).unwrap_or("").to_string();
    let reason = req.reason.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let mut tx = st.db.begin().await?;
    let mut t = load_task(&mut *tx, team, task_ref, true).await?;
    ensure_not_archived(&t)?;
    if !can_edit(auth, &t) {
        return Err(forbidden("没有权限变更该任务状态（需要是工作区管理员、项目负责人、创建人或负责人）"));
    }
    let ctx = ActorCtx::from_auth(auth);
    let old_status = t.status.clone();
    let (new_status, new_reason, summary, extra): (&str, Option<String>, String, Value) = match action.as_str() {
        "start" => {
            if t.status != "pending" {
                return Err(invalid_transition(format!("只有待开始的任务可以开始，当前状态：{}", status_label(&t.status))));
            }
            if t.assignee_id.is_none() {
                return Err(invalid_transition("任务尚未分配负责人，无法开始"));
            }
            ensure_dependencies_done(&mut *tx, t.id).await?;
            ("in_progress", None, "开始任务：待开始 → 进行中".to_string(), json!({}))
        }
        "pause" => {
            if t.status != "in_progress" {
                return Err(invalid_transition(format!("只有进行中的任务可以暂停，当前状态：{}", status_label(&t.status))));
            }
            let r = reason.clone().ok_or_else(|| validation("暂停任务必须填写原因 reason"))?;
            (
                "paused",
                Some(r.clone()),
                format!("暂停任务：进行中 → 已暂停，原因：{}", short(&r, 80)),
                json!({ "reason": r }),
            )
        }
        "resume" => {
            if t.status != "paused" {
                return Err(invalid_transition(format!("只有已暂停的任务可以恢复，当前状态：{}", status_label(&t.status))));
            }
            ensure_dependencies_done(&mut *tx, t.id).await?;
            ("in_progress", None, "恢复任务：已暂停 → 进行中".to_string(), json!({}))
        }
        "cancel" => {
            if !["unassigned", "pending", "in_progress", "paused"].contains(&t.status.as_str()) {
                return Err(invalid_transition(format!(
                    "当前状态（{}）不能取消；待验收任务请先退回，已完成任务不可取消",
                    status_label(&t.status)
                )));
            }
            let r = reason.clone().ok_or_else(|| validation("取消任务必须填写原因 reason"))?;
            (
                "cancelled",
                Some(r.clone()),
                format!("取消任务：{} → 已取消，原因：{}", status_label(&t.status), short(&r, 80)),
                json!({ "reason": r }),
            )
        }
        _ => return Err(validation("action 必须是 start / pause / resume / cancel 之一")),
    };
    t.status = new_status.to_string();
    t.status_reason = new_reason;
    sqlx::query("UPDATE tm_tasks SET status = $3, status_reason = $4, updated_at = now() WHERE team_id = $1 AND id = $2")
        .bind(team)
        .bind(t.id)
        .bind(&t.status)
        .bind(&t.status_reason)
        .execute(&mut *tx)
        .await?;
    add_activity(
        &mut *tx,
        Activity {
            task_id: t.id,
            actor: auth,
            ctx: &ctx,
            action: "status_changed",
            summary,
            field: Some("status"),
            old_value: Some(json!(old_status)),
            new_value: Some(json!(new_status)),
            content: None,
            metadata: extra,
        },
    )
    .await?;
    tx.commit().await?;
    detail_by_id(st, auth, team, t.id).await
}

// ---------------------------------------------------------------------------
// task_update_progress
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProgressReq {
    id: Option<String>,
    progress: Option<i64>,
    completed_work: Option<String>,
    remaining_work: Option<String>,
    issues: Option<String>,
    risks: Option<String>,
    estimated_completion_at: Option<String>,
    session_id: Option<String>,
    tool_name: Option<String>,
}

pub async fn task_update_progress(st: &AppState, auth: &Auth, args: Value) -> ApiResult<Value> {
    ensure_writer(auth)?;
    let team = auth.team()?;
    let me = auth.user.id;
    let req: ProgressReq = parse_req(args)?;
    let task_ref = req.id.as_deref().ok_or_else(|| validation("缺少任务编号 id"))?;
    let progress = req.progress.ok_or_else(|| validation("缺少完成比例 progress"))?;
    if !(0..=100).contains(&progress) {
        return Err(validation("progress 必须在 0 到 100 之间"));
    }
    let completed_work = req.completed_work.as_deref().map(str::trim).unwrap_or("").to_string();
    if completed_work.is_empty() {
        return Err(validation("本次完成内容 completedWork 不能为空"));
    }
    let estimated = date_value(&req.estimated_completion_at, "estimatedCompletionAt")?;
    let ctx = ActorCtx::with_session(auth, req.session_id.as_deref(), req.tool_name.as_deref());

    let mut tx = st.db.begin().await?;
    let t = load_task(&mut *tx, team, task_ref, true).await?;
    ensure_not_archived(&t)?;
    let collab = is_collaborator(&mut *tx, t.id, me).await?;
    let participant = is_participant(&mut *tx, t.id, me).await?;
    if !(can_edit(auth, &t) || collab || participant) {
        return Err(forbidden("只有负责人、创建人、项目负责人、工作区管理员、协作人员或研发参与人员可以更新进度"));
    }
    if t.status != "in_progress" {
        return Err(invalid_transition(format!(
            "只有进行中的任务可以更新进度，当前状态：{}（待开始任务请先开始，待验收/已完成/已取消任务不可更新）",
            status_label(&t.status)
        )));
    }
    let record_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO tm_task_progress (id, task_id, reported_by, progress, completed_work, remaining_work, issues, risks, estimated_completion_at, session_id) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
    )
    .bind(record_id)
    .bind(t.id)
    .bind(me)
    .bind(progress as i32)
    .bind(&completed_work)
    .bind(req.remaining_work.as_deref().unwrap_or("").trim())
    .bind(req.issues.as_deref().unwrap_or("").trim())
    .bind(req.risks.as_deref().unwrap_or("").trim())
    .bind(estimated)
    .bind(&ctx.session_id)
    .execute(&mut *tx)
    .await?;
    let old_progress = t.progress;
    sqlx::query("UPDATE tm_tasks SET progress = $3, updated_at = now() WHERE team_id = $1 AND id = $2")
        .bind(team)
        .bind(t.id)
        .bind(progress as i32)
        .execute(&mut *tx)
        .await?;
    add_activity(
        &mut *tx,
        Activity {
            task_id: t.id,
            actor: auth,
            ctx: &ctx,
            action: "progress_updated",
            summary: format!("更新进度至 {progress}%：{}", short(&completed_work, 80)),
            field: Some("progress"),
            old_value: Some(json!(old_progress)),
            new_value: Some(json!(progress)),
            content: Some(&completed_work),
            metadata: json!({
                "recordId": record_id,
                "remainingWork": req.remaining_work.as_deref().unwrap_or("").trim(),
                "issues": req.issues.as_deref().unwrap_or("").trim(),
                "risks": req.risks.as_deref().unwrap_or("").trim(),
                "estimatedCompletionAt": estimated.map(|d| d.format("%Y-%m-%d").to_string()),
            }),
        },
    )
    .await?;
    tx.commit().await?;
    detail_by_id(st, auth, team, t.id).await
}

// ---------------------------------------------------------------------------
// task_add_comment
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommentReq {
    id: Option<String>,
    content: Option<String>,
    text: Option<String>,
    session_id: Option<String>,
    tool_name: Option<String>,
}

pub async fn task_add_comment(st: &AppState, auth: &Auth, args: Value) -> ApiResult<Value> {
    ensure_writer(auth)?;
    let team = auth.team()?;
    let req: CommentReq = parse_req(args)?;
    let task_ref = req.id.as_deref().ok_or_else(|| validation("缺少任务编号 id"))?;
    let content = req
        .content
        .as_deref()
        .or(req.text.as_deref())
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    if content.is_empty() {
        return Err(validation("评论内容 content 不能为空"));
    }
    if content.chars().count() > 10000 {
        return Err(validation("评论内容不能超过 10000 个字符"));
    }
    let t = load_task(&st.db, team, task_ref, false).await?;
    ensure_not_archived(&t)?;
    let ctx = ActorCtx::with_session(auth, req.session_id.as_deref(), req.tool_name.as_deref());
    let id = Uuid::new_v4();
    let now = Utc::now();
    sqlx::query(
        "INSERT INTO tm_task_activities (id, task_id, actor_id, actor_type, action, summary, content, metadata, session_id, tool_name, created_at) \
         VALUES ($1, $2, $3, $4, 'comment', $5, $6, $7, $8, $9, $10)",
    )
    .bind(id)
    .bind(t.id)
    .bind(auth.user.id)
    .bind(ctx.actor_type)
    .bind(format!("评论：{}", short(&content, 80)))
    .bind(&content)
    .bind(json!({}))
    .bind(&ctx.session_id)
    .bind(&ctx.tool_name)
    .bind(now)
    .execute(&st.db)
    .await?;
    sqlx::query("UPDATE tm_tasks SET updated_at = now() WHERE id = $1").bind(t.id).execute(&st.db).await?;
    detail_by_id(st, auth, team, t.id).await
}

// ---------------------------------------------------------------------------
// reviews
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubmitReviewReq {
    id: Option<String>,
    delivery_note: Option<String>,
    deliverables: Option<Value>,
    artifact_ids: Option<Vec<String>>,
    session_id: Option<String>,
    tool_name: Option<String>,
}

pub async fn task_submit_review(st: &AppState, auth: &Auth, args: Value) -> ApiResult<Value> {
    ensure_writer(auth)?;
    let team = auth.team()?;
    let me = auth.user.id;
    let req: SubmitReviewReq = parse_req(args)?;
    let task_ref = req.id.as_deref().ok_or_else(|| validation("缺少任务编号 id"))?;
    let note = req.delivery_note.as_deref().map(str::trim).unwrap_or("").to_string();
    if note.is_empty() {
        return Err(validation("交付说明 deliveryNote 不能为空"));
    }
    let ctx = ActorCtx::with_session(auth, req.session_id.as_deref(), req.tool_name.as_deref());
    let mut tx = st.db.begin().await?;
    let t = load_task(&mut *tx, team, task_ref, true).await?;
    ensure_not_archived(&t)?;
    let participant = is_participant(&mut *tx, t.id, me).await?;
    if !(can_edit(auth, &t) || participant) {
        return Err(forbidden("只有负责人、创建人、项目负责人、工作区管理员或研发参与人员可以提交验收"));
    }
    if t.status != "in_progress" {
        return Err(invalid_transition(format!(
            "只有进行中的任务可以提交验收，当前状态：{}",
            status_label(&t.status)
        )));
    }
    let (pending,): (i64,) = sqlx::query_as("SELECT count(*) FROM tm_task_reviews WHERE task_id = $1 AND status = 'pending'")
        .bind(t.id)
        .fetch_one(&mut *tx)
        .await?;
    if pending > 0 {
        return Err(invalid_transition("该任务已有待验收的申请，请等待验收结果"));
    }
    let round: i32 = sqlx::query_scalar("SELECT coalesce(max(round), 0) + 1 FROM tm_task_reviews WHERE task_id = $1")
        .bind(t.id)
        .fetch_one(&mut *tx)
        .await?;
    let mut deliverables: Vec<Value> = match req.deliverables {
        Some(Value::Array(a)) => a,
        Some(Value::Null) | None => vec![],
        Some(other) => vec![other],
    };
    if let Some(ids) = &req.artifact_ids {
        for raw in ids {
            let rid = raw.trim();
            if rid.is_empty() {
                continue;
            }
            let aid = Uuid::parse_str(rid).map_err(|_| validation(format!("交付物 artifactId 无效：{rid}")))?;
            let r = sqlx::query(
                "SELECT id, artifact_type, name, path_or_url, repository, commit_id, version FROM tm_task_artifacts \
                 WHERE task_id = $1 AND id = $2 AND status <> 'removed'",
            )
            .bind(t.id)
            .bind(aid)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| validation(format!("交付物不存在或已移除：{rid}")))?;
            deliverables.push(json!({
                "artifactId": r.get::<Uuid, _>("id"),
                "type": r.get::<String, _>("artifact_type"),
                "name": r.get::<String, _>("name"),
                "pathOrUrl": r.get::<String, _>("path_or_url"),
                "repository": r.get::<String, _>("repository"),
                "commitId": r.get::<String, _>("commit_id"),
                "version": r.get::<String, _>("version"),
            }));
        }
    }
    let review_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO tm_task_reviews (id, task_id, round, submitter_id, delivery_note, deliverables, reviewer_id, session_id) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(review_id)
    .bind(t.id)
    .bind(round)
    .bind(me)
    .bind(&note)
    .bind(Value::Array(deliverables))
    .bind(t.reviewer_id)
    .bind(&ctx.session_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE tm_tasks SET status = 'pending_review', status_reason = NULL, updated_at = now() WHERE team_id = $1 AND id = $2")
        .bind(team)
        .bind(t.id)
        .execute(&mut *tx)
        .await?;
    add_activity(
        &mut *tx,
        Activity {
            task_id: t.id,
            actor: auth,
            ctx: &ctx,
            action: "review_submitted",
            summary: format!("提交第 {round} 轮验收：{}", short(&note, 80)),
            field: Some("status"),
            old_value: Some(json!("in_progress")),
            new_value: Some(json!("pending_review")),
            content: Some(&note),
            metadata: json!({ "reviewId": review_id, "round": round, "reviewerId": t.reviewer_id }),
        },
    )
    .await?;
    tx.commit().await?;
    detail_by_id(st, auth, team, t.id).await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReviewReq {
    id: Option<String>,
    review_id: Option<String>,
    conclusion: Option<String>,
    comment: Option<String>,
    criteria_results: Option<Value>,
    session_id: Option<String>,
    tool_name: Option<String>,
}

pub async fn task_review(st: &AppState, auth: &Auth, args: Value) -> ApiResult<Value> {
    ensure_writer(auth)?;
    let team = auth.team()?;
    let me = auth.user.id;
    let req: ReviewReq = parse_req(args)?;
    let task_ref = req.id.as_deref().ok_or_else(|| validation("缺少任务编号 id"))?;
    let conclusion = req.conclusion.as_deref().map(str::trim).unwrap_or("").to_string();
    if conclusion != "approved" && conclusion != "rejected" {
        return Err(validation("conclusion 必须是 approved（验收通过）或 rejected（退回修改）"));
    }
    let comment = req.comment.as_deref().map(str::trim).unwrap_or("").to_string();
    if conclusion == "rejected" && comment.is_empty() {
        return Err(validation("退回修改时必须填写验收意见 comment"));
    }
    let ctx = ActorCtx::with_session(auth, req.session_id.as_deref(), req.tool_name.as_deref());
    let mut tx = st.db.begin().await?;
    let mut t = load_task(&mut *tx, team, task_ref, true).await?;
    ensure_not_archived(&t)?;
    if t.status != "pending_review" {
        return Err(invalid_transition(format!(
            "只有待验收的任务可以验收，当前状态：{}",
            status_label(&t.status)
        )));
    }
    if t.assignee_id == Some(me) {
        return Err(forbidden("任务负责人不能验收自己负责的任务"));
    }
    let is_designated = t.reviewer_id == Some(me);
    let fallback = t.reviewer_id.is_none() && (auth.is_admin() || t.project_owner_id == Some(me));
    if !is_designated && !fallback {
        return Err(forbidden("只有任务指定的验收人（未指定时的工作区管理员或项目负责人）可以验收"));
    }
    let review_id: Uuid = match req.review_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(rid) => {
            let rid = Uuid::parse_str(rid).map_err(|_| validation("reviewId 格式无效"))?;
            let r: Option<(Uuid,)> = sqlx::query_as("SELECT id FROM tm_task_reviews WHERE id = $1 AND task_id = $2 AND status = 'pending' FOR UPDATE")
                .bind(rid)
                .bind(t.id)
                .fetch_optional(&mut *tx)
                .await?;
            r.map(|x| x.0).ok_or_else(|| not_found("待验收记录不存在或已处理"))?
        }
        None => {
            let r: Option<(Uuid,)> = sqlx::query_as(
                "SELECT id FROM tm_task_reviews WHERE task_id = $1 AND status = 'pending' ORDER BY round DESC LIMIT 1 FOR UPDATE",
            )
            .bind(t.id)
            .fetch_optional(&mut *tx)
            .await?;
            r.map(|x| x.0).ok_or_else(|| invalid_transition("没有待验收的申请"))?
        }
    };
    let round: i32 = sqlx::query_scalar("SELECT round FROM tm_task_reviews WHERE id = $1")
        .bind(review_id)
        .fetch_one(&mut *tx)
        .await?;
    let criteria = req.criteria_results.clone().unwrap_or(Value::Null);
    let criteria_db = if criteria.is_null() { None } else { Some(criteria.clone()) };
    sqlx::query(
        "UPDATE tm_task_reviews SET status = $2, reviewer_id = $3, reviewed_at = now(), conclusion = $4, comment = $5, criteria_results = $6 WHERE id = $1",
    )
    .bind(review_id)
    .bind(&conclusion)
    .bind(me)
    .bind(&conclusion)
    .bind(&comment)
    .bind(&criteria_db)
    .execute(&mut *tx)
    .await?;

    let old_status = t.status.clone();
    let summary;
    let action;
    let mut meta = json!({
        "reviewId": review_id,
        "round": round,
        "conclusion": conclusion,
        "comment": comment,
        "criteriaResults": criteria,
    });
    if conclusion == "approved" {
        meta["progressBefore"] = json!(t.progress);
        sqlx::query(
            "UPDATE tm_tasks SET status = 'completed', progress = 100, actual_completed_at = now(), status_reason = NULL, updated_at = now() \
             WHERE team_id = $1 AND id = $2",
        )
        .bind(team)
        .bind(t.id)
        .execute(&mut *tx)
        .await?;
        t.status = "completed".into();
        t.progress = 100;
        action = "review_approved";
        summary = format!("验收通过（第 {round} 轮）{}", if comment.is_empty() { String::new() } else { format!("：{}", short(&comment, 80)) });
    } else {
        sqlx::query(
            "UPDATE tm_tasks SET status = 'in_progress', actual_completed_at = NULL, status_reason = $3, updated_at = now() WHERE team_id = $1 AND id = $2",
        )
        .bind(team)
        .bind(t.id)
        .bind(&comment)
        .execute(&mut *tx)
        .await?;
        t.status = "in_progress".into();
        action = "review_rejected";
        summary = format!("验收退回（第 {round} 轮）：{}", short(&comment, 80));
    }
    add_activity(
        &mut *tx,
        Activity {
            task_id: t.id,
            actor: auth,
            ctx: &ctx,
            action,
            summary,
            field: Some("status"),
            old_value: Some(json!(old_status)),
            new_value: Some(json!(t.status)),
            content: if comment.is_empty() { None } else { Some(&comment) },
            metadata: meta,
        },
    )
    .await?;
    tx.commit().await?;
    detail_by_id(st, auth, team, t.id).await
}

// ---------------------------------------------------------------------------
// dependencies
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DepReq {
    id: Option<String>,
    depends_on: Option<String>,
}

pub async fn task_add_dependency(st: &AppState, auth: &Auth, args: Value) -> ApiResult<Value> {
    ensure_writer(auth)?;
    let team = auth.team()?;
    let req: DepReq = parse_req(args)?;
    let task_ref = req.id.as_deref().ok_or_else(|| validation("缺少任务编号 id"))?;
    let dep_ref = req.depends_on.as_deref().map(str::trim).filter(|s| !s.is_empty()).ok_or_else(|| validation("缺少前置任务 dependsOn"))?;
    let mut tx = st.db.begin().await?;
    let t = load_task(&mut *tx, team, task_ref, true).await?;
    ensure_not_archived(&t)?;
    if !can_edit(auth, &t) {
        return Err(forbidden("没有权限维护该任务的依赖关系"));
    }
    let d = load_task(&mut *tx, team, dep_ref, false).await?;
    if d.id == t.id {
        return Err(validation("任务不能依赖自身"));
    }
    if d.status == "cancelled" {
        return Err(validation(format!("不能依赖已取消的任务 {}", task_label(&d.task_no, &d.title))));
    }
    if d.archived_at.is_some() {
        return Err(validation(format!("不能依赖已归档的任务 {}", task_label(&d.task_no, &d.title))));
    }
    if cycle_if_depends(&mut *tx, t.id, d.id).await? {
        return Err(validation(format!("添加依赖会形成循环：{} 已直接或间接依赖当前任务", task_label(&d.task_no, &d.title))));
    }
    let res = sqlx::query("INSERT INTO tm_task_dependencies (task_id, depends_on_id, created_by) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING")
        .bind(t.id)
        .bind(d.id)
        .bind(auth.user.id)
        .execute(&mut *tx)
        .await?;
    if res.rows_affected() > 0 {
        let ctx = ActorCtx::from_auth(auth);
        add_activity(
            &mut *tx,
            Activity {
                task_id: t.id,
                actor: auth,
                ctx: &ctx,
                action: "dependency_added",
                summary: format!("添加前置依赖：{}", task_label(&d.task_no, &d.title)),
                field: Some("dependsOn"),
                old_value: None,
                new_value: Some(json!({ "taskId": d.id, "taskNo": d.task_no })),
                content: None,
                metadata: json!({}),
            },
        )
        .await?;
    }
    tx.commit().await?;
    detail_by_id(st, auth, team, t.id).await
}

pub async fn task_remove_dependency(st: &AppState, auth: &Auth, args: Value) -> ApiResult<Value> {
    ensure_writer(auth)?;
    let team = auth.team()?;
    let req: DepReq = parse_req(args)?;
    let task_ref = req.id.as_deref().ok_or_else(|| validation("缺少任务编号 id"))?;
    let dep_ref = req.depends_on.as_deref().map(str::trim).filter(|s| !s.is_empty()).ok_or_else(|| validation("缺少前置任务 dependsOn"))?;
    let mut tx = st.db.begin().await?;
    let t = load_task(&mut *tx, team, task_ref, true).await?;
    ensure_not_archived(&t)?;
    if !can_edit(auth, &t) {
        return Err(forbidden("没有权限维护该任务的依赖关系"));
    }
    let d = load_task(&mut *tx, team, dep_ref, false).await?;
    let res = sqlx::query("DELETE FROM tm_task_dependencies WHERE task_id = $1 AND depends_on_id = $2")
        .bind(t.id)
        .bind(d.id)
        .execute(&mut *tx)
        .await?;
    if res.rows_affected() > 0 {
        let ctx = ActorCtx::from_auth(auth);
        add_activity(
            &mut *tx,
            Activity {
                task_id: t.id,
                actor: auth,
                ctx: &ctx,
                action: "dependency_removed",
                summary: format!("移除前置依赖：{}", task_label(&d.task_no, &d.title)),
                field: Some("dependsOn"),
                old_value: Some(json!({ "taskId": d.id, "taskNo": d.task_no })),
                new_value: None,
                content: None,
                metadata: json!({}),
            },
        )
        .await?;
        sqlx::query("UPDATE tm_tasks SET updated_at = now() WHERE id = $1").bind(t.id).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    detail_by_id(st, auth, team, t.id).await
}

// ---------------------------------------------------------------------------
// archive / delete / history
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ArchiveReq {
    id: Option<String>,
    archived: Option<bool>,
}

pub async fn task_archive(st: &AppState, auth: &Auth, args: Value) -> ApiResult<Value> {
    ensure_writer(auth)?;
    let team = auth.team()?;
    let req: ArchiveReq = parse_req(args)?;
    let task_ref = req.id.as_deref().ok_or_else(|| validation("缺少任务编号 id"))?;
    let archived = req.archived.unwrap_or(true);
    let mut tx = st.db.begin().await?;
    let t = load_task(&mut *tx, team, task_ref, true).await?;
    if !can_manage(auth, &t) {
        return Err(forbidden("只有工作区管理员、项目负责人或创建人可以归档/取消归档任务"));
    }
    let changed = archived != t.archived_at.is_some();
    if changed {
        sqlx::query("UPDATE tm_tasks SET archived_at = CASE WHEN $3 THEN now() ELSE NULL END, updated_at = now() WHERE team_id = $1 AND id = $2")
            .bind(team)
            .bind(t.id)
            .bind(archived)
            .execute(&mut *tx)
            .await?;
        let ctx = ActorCtx::from_auth(auth);
        add_activity(
            &mut *tx,
            Activity {
                task_id: t.id,
                actor: auth,
                ctx: &ctx,
                action: if archived { "archived" } else { "unarchived" },
                summary: if archived { "归档任务".to_string() } else { "取消归档".to_string() },
                field: Some("archivedAt"),
                old_value: Some(json!(t.archived_at)),
                new_value: Some(if archived { json!(Utc::now()) } else { Value::Null }),
                content: None,
                metadata: json!({}),
            },
        )
        .await?;
    }
    tx.commit().await?;
    detail_by_id(st, auth, team, t.id).await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct IdReq {
    id: Option<String>,
}

pub async fn task_delete(st: &AppState, auth: &Auth, args: Value) -> ApiResult<Value> {
    ensure_writer(auth)?;
    let team = auth.team()?;
    let req: IdReq = parse_req(args)?;
    let task_ref = req.id.as_deref().ok_or_else(|| validation("缺少任务编号 id"))?;
    let mut tx = st.db.begin().await?;
    let t = load_task(&mut *tx, team, task_ref, true).await?;
    if !(auth.is_admin() || t.created_by == Some(auth.user.id)) {
        return Err(forbidden("只有工作区管理员或任务创建人可以删除任务"));
    }
    let (children,): (i64,) = sqlx::query_as("SELECT count(*) FROM tm_tasks WHERE parent_id = $1 AND deleted_at IS NULL")
        .bind(t.id)
        .fetch_one(&mut *tx)
        .await?;
    if children > 0 {
        return Err(validation("该任务存在子任务，请先删除或移出子任务后再删除"));
    }
    let ctx = ActorCtx::from_auth(auth);
    add_activity(
        &mut *tx,
        Activity {
            task_id: t.id,
            actor: auth,
            ctx: &ctx,
            action: "deleted",
            summary: format!("删除任务 {}：{}", t.task_no, t.title),
            field: None,
            old_value: None,
            new_value: None,
            content: None,
            metadata: json!({}),
        },
    )
    .await?;
    sqlx::query("UPDATE tm_tasks SET deleted_at = now(), updated_at = now() WHERE team_id = $1 AND id = $2")
        .bind(team)
        .bind(t.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(json!({ "id": t.id, "taskNo": t.task_no, "deleted": true }))
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct HistoryReq {
    id: Option<String>,
    action: Option<String>,
    page: Option<i64>,
    page_size: Option<i64>,
}

pub async fn task_history(st: &AppState, auth: &Auth, args: Value) -> ApiResult<Value> {
    let team = auth.team()?;
    let req: HistoryReq = parse_req(args)?;
    let task_ref = req.id.as_deref().ok_or_else(|| validation("缺少任务编号 id"))?;
    let t = load_task(&st.db, team, task_ref, false).await?;
    let page = req.page.unwrap_or(1).max(1);
    let page_size = req.page_size.unwrap_or(50).clamp(1, 200);
    let offset = (page - 1) * page_size;
    let action = req.action.unwrap_or_default();
    let action = action.trim().to_string();
    let (total,): (i64,) = sqlx::query_as("SELECT count(*) FROM tm_task_activities WHERE task_id = $1 AND ($2 = '' OR action = $2)")
        .bind(t.id)
        .bind(&action)
        .fetch_one(&st.db)
        .await?;
    let items = task_activities(&st.db, t.id, Some(&action), page_size, offset).await?;
    Ok(json!({
        "taskId": t.id,
        "taskNo": t.task_no,
        "items": items,
        "total": total,
        "page": page,
        "pageSize": page_size,
    }))
}
