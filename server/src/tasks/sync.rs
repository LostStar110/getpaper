//! AI development sync: participants, sessions, progress, commits, test results and artifacts.
//!
//! `task_sync_development` only touches the fields explicitly present in the request
//! (partial update), runs in a single transaction, auto-claims unassigned tasks and can
//! never move a task to `completed` (acceptance is a human decision: `task_submit_review`
//! + `task_review`).

use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::PgConnection;
use uuid::Uuid;

use super::artifact::{fetch_artifact, make_dedupe_key, upsert_artifact_tx, ArtifactInput};
use super::*;

fn brief(s: &str, n: usize) -> String {
    let v: String = s.chars().take(n).collect();
    if s.chars().count() > n {
        format!("{v}…")
    } else {
        v
    }
}

fn opt_s(v: &Option<String>) -> String {
    v.as_deref().unwrap_or("").trim().to_string()
}

fn non_empty<'a>(v: &'a Option<String>) -> Option<&'a str> {
    v.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

// ---------------------------------------------------------------------------
// session_list
// ---------------------------------------------------------------------------

pub async fn session_list(st: &AppState, auth: &Auth, args: Value) -> ApiResult<Value> {
    let team = auth.team()?;
    let id = args
        .get("id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| validation("缺少任务编号 id"))?;
    let t = load_task(&st.db, team, id, false).await?;
    Ok(json!({
        "taskId": t.id,
        "taskNo": t.task_no,
        "items": task_sessions(&st.db, t.id).await?,
    }))
}

// ---------------------------------------------------------------------------
// task_sync_development
// ---------------------------------------------------------------------------

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase")]
struct ArtifactIn {
    #[serde(rename = "type")]
    artifact_type: Option<String>,
    name: Option<String>,
    description: Option<String>,
    path_or_url: Option<String>,
    repository: Option<String>,
    branch: Option<String>,
    commit_id: Option<String>,
    version: Option<String>,
    artifact_key: Option<String>,
    dedupe_key: Option<String>,
    status: Option<String>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase")]
struct ArtifactUpdateIn {
    artifact_id: Option<String>,
    artifact_key: Option<String>,
    dedupe_key: Option<String>,
    #[serde(rename = "type")]
    artifact_type: Option<String>,
    name: Option<String>,
    description: Option<String>,
    path_or_url: Option<String>,
    repository: Option<String>,
    branch: Option<String>,
    commit_id: Option<String>,
    version: Option<String>,
    status: Option<String>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase")]
struct CommitIn {
    repository: Option<String>,
    branch: Option<String>,
    #[serde(alias = "hash", alias = "sha")]
    commit_id: Option<String>,
    message: Option<String>,
    #[serde(default)]
    files: Vec<String>,
    url: Option<String>,
    name: Option<String>,
    artifact_key: Option<String>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase")]
struct TestResultIn {
    passed: Option<bool>,
    name: Option<String>,
    command: Option<String>,
    report_path: Option<String>,
    summary: Option<String>,
    passed_count: Option<i64>,
    failed_count: Option<i64>,
    skipped_count: Option<i64>,
    artifact_key: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct SyncReq {
    id: Option<String>,
    session_id: Option<String>,
    tool_name: Option<String>,
    tool: Option<String>,
    work_note: Option<String>,
    progress: Option<i64>,
    completed_work: Option<String>,
    remaining_work: Option<String>,
    issues: Option<String>,
    risks: Option<String>,
    estimated_completion_at: Option<String>,
    #[serde(default)]
    artifacts: Vec<ArtifactIn>,
    #[serde(default)]
    artifact_updates: Vec<ArtifactUpdateIn>,
    #[serde(default)]
    commits: Vec<CommitIn>,
    test_result: Option<TestResultIn>,
    pending_items: Option<String>,
    repository: Option<String>,
    branch: Option<String>,
    claim: Option<bool>,
    session_status: Option<String>,
}

async fn sync_upsert(
    conn: &mut PgConnection,
    t: &TaskRow,
    auth: &Auth,
    ctx: &ActorCtx,
    input: ArtifactInput,
) -> ApiResult<(Value, bool)> {
    let name_for_summary = input.name.clone();
    let kind_for_summary = input.artifact_type.clone();
    let (id, inserted) = upsert_artifact_tx(&mut *conn, t.id, auth, ctx, &input, true).await?;
    let art = fetch_artifact(&mut *conn, id).await?;
    add_activity(
        &mut *conn,
        Activity {
            task_id: t.id,
            actor: auth,
            ctx,
            action: if inserted { "artifact_added" } else { "artifact_updated" },
            summary: format!(
                "{}研发产物：{}（{}）",
                if inserted { "新增" } else { "更新" },
                brief(&name_for_summary, 60),
                artifact_type_label(&kind_for_summary)
            ),
            field: Some("artifacts"),
            old_value: None,
            new_value: None,
            content: None,
            metadata: json!({
                "artifactId": id,
                "type": input.artifact_type,
                "name": input.name,
                "pathOrUrl": input.path_or_url,
                "commitId": input.commit_id,
                "repository": input.repository,
                "branch": input.branch,
                "inserted": inserted,
                "source": "sync",
            }),
        },
    )
    .await?;
    Ok((art, inserted))
}

pub async fn task_sync_development(st: &AppState, auth: &Auth, args: Value) -> ApiResult<Value> {
    ensure_writer(auth)?;
    let team = auth.team()?;
    let me = auth.user.id;
    let req: SyncReq = parse_req(args)?;

    let task_ref = req
        .id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| validation("缺少任务编号 id"))?
        .to_string();
    if let Some(p) = req.progress {
        if !(0..=100).contains(&p) {
            return Err(validation("progress 必须在 0 到 100 之间"));
        }
    }
    let estimated = date_value(&req.estimated_completion_at, "estimatedCompletionAt")?;
    let session_id = req.session_id.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let tool_name = req
        .tool_name
        .as_deref()
        .or(req.tool.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let ctx = ActorCtx::with_session(auth, session_id.as_deref(), tool_name.as_deref());
    let session_status = req.session_status.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    if let Some(s) = &session_status {
        check_choice(s, &["active", "idle", "closed"], "sessionStatus")?;
    }
    let repository = opt_s(&req.repository);
    let branch = opt_s(&req.branch);
    let work_note = trimmed(&req.work_note);
    let completed_work = trimmed(&req.completed_work);
    let progress_note = completed_work.clone().or_else(|| work_note.clone());
    if req.progress.is_some() && progress_note.is_none() {
        return Err(validation("同步进度 progress 时必须提供 completedWork（或 workNote）"));
    }

    let mut tx = st.db.begin().await?;
    let mut t = load_task(&mut *tx, team, &task_ref, true).await?;
    ensure_not_archived(&t)?;
    if matches!(t.status.as_str(), "completed" | "cancelled") {
        return Err(invalid_transition(format!(
            "{}的任务不可同步研发进展",
            status_label(&t.status)
        )));
    }

    // --- auto-claim: only when the task has no assignee (never overwrite) -------------
    let mut claimed = false;
    if t.assignee_id.is_none() && req.claim != Some(false) {
        let old_status = t.status.clone();
        let new_status = if old_status == "unassigned" { "pending".to_string() } else { old_status.clone() };
        sqlx::query("UPDATE tm_tasks SET assignee_id = $3, status = $4, updated_at = now() WHERE team_id = $1 AND id = $2")
            .bind(team)
            .bind(t.id)
            .bind(me)
            .bind(&new_status)
            .execute(&mut *tx)
            .await?;
        add_activity(
            &mut *tx,
            Activity {
                task_id: t.id,
                actor: auth,
                ctx: &ctx,
                action: "assigned",
                summary: format!("研发同步自动认领任务，负责人设为 {}", auth.user.name),
                field: Some("assignee_id"),
                old_value: Some(Value::Null),
                new_value: Some(json!(me)),
                content: None,
                metadata: json!({
                    "autoClaim": true,
                    "reason": "auto_claim",
                    "oldStatus": old_status,
                    "newStatus": new_status,
                    "sessionId": session_id,
                    "toolName": tool_name,
                }),
            },
        )
        .await?;
        t.assignee_id = Some(me);
        t.status = new_status;
        claimed = true;
    }

    // --- participant: anyone acting on the task who is not the assignee --------------
    let mut joined_participant = false;
    if t.assignee_id != Some(me) {
        let sid = session_id.clone().unwrap_or_default();
        let row = sqlx::query(
            "INSERT INTO tm_task_participants (task_id, user_id, first_joined_at, last_joined_at, session_refs) \
             VALUES ($1, $2, now(), now(), CASE WHEN $3 = '' THEN '[]'::jsonb ELSE jsonb_build_array($3) END) \
             ON CONFLICT (task_id, user_id) DO UPDATE SET last_joined_at = now(), \
               session_refs = CASE WHEN $3 = '' OR tm_task_participants.session_refs ? $3 THEN tm_task_participants.session_refs \
                                   ELSE tm_task_participants.session_refs || jsonb_build_array($3) END \
             RETURNING (xmax = 0) AS inserted",
        )
        .bind(t.id)
        .bind(me)
        .bind(&sid)
        .fetch_one(&mut *tx)
        .await?;
        let inserted: bool = row.get("inserted");
        if inserted {
            joined_participant = true;
            add_activity(
                &mut *tx,
                Activity {
                    task_id: t.id,
                    actor: auth,
                    ctx: &ctx,
                    action: "participant_joined",
                    summary: format!("{}以研发参与人身份加入任务", auth.user.name),
                    field: Some("participants"),
                    old_value: None,
                    new_value: Some(json!(me)),
                    content: None,
                    metadata: json!({
                        "autoJoined": true,
                        "sessionId": session_id,
                        "toolName": tool_name,
                    }),
                },
            )
            .await?;
        }
    }

    // --- AI session -------------------------------------------------------------------
    if let Some(sid) = &session_id {
        let tn = tool_name.clone().unwrap_or_default();
        let st_val = session_status.clone().unwrap_or_default();
        sqlx::query(
            "INSERT INTO tm_task_sessions (id, task_id, user_id, tool_name, session_id, repository, branch, status, started_at, last_active_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, COALESCE(NULLIF($8, ''), 'active'), now(), now()) \
             ON CONFLICT (task_id, user_id, session_id) DO UPDATE SET \
               tool_name = CASE WHEN EXCLUDED.tool_name <> '' THEN EXCLUDED.tool_name ELSE tm_task_sessions.tool_name END, \
               repository = CASE WHEN EXCLUDED.repository <> '' THEN EXCLUDED.repository ELSE tm_task_sessions.repository END, \
               branch = CASE WHEN EXCLUDED.branch <> '' THEN EXCLUDED.branch ELSE tm_task_sessions.branch END, \
               status = CASE WHEN $8 <> '' THEN $8 ELSE tm_task_sessions.status END, \
               last_active_at = now()",
        )
        .bind(Uuid::new_v4())
        .bind(t.id)
        .bind(me)
        .bind(&tn)
        .bind(sid)
        .bind(&repository)
        .bind(&branch)
        .bind(&st_val)
        .execute(&mut *tx)
        .await?;
    }

    // --- progress (only in_progress tasks) --------------------------------------------
    let mut progress_recorded = false;
    if let Some(p) = req.progress {
        if t.status != "in_progress" {
            return Err(invalid_transition(format!(
                "只有进行中的任务可以更新进度，当前状态：{}（待开始任务请先调用 task_transition start）",
                status_label(&t.status)
            )));
        }
        let note = progress_note.clone().unwrap_or_default();
        let record_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO tm_task_progress (id, task_id, reported_by, progress, completed_work, remaining_work, issues, risks, estimated_completion_at, session_id) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
        )
        .bind(record_id)
        .bind(t.id)
        .bind(me)
        .bind(p as i32)
        .bind(&note)
        .bind(req.remaining_work.as_deref().unwrap_or("").trim())
        .bind(req.issues.as_deref().unwrap_or("").trim())
        .bind(req.risks.as_deref().unwrap_or("").trim())
        .bind(estimated)
        .bind(&session_id)
        .execute(&mut *tx)
        .await?;
        let old_progress = t.progress;
        sqlx::query("UPDATE tm_tasks SET progress = $3, updated_at = now() WHERE team_id = $1 AND id = $2")
            .bind(team)
            .bind(t.id)
            .bind(p as i32)
            .execute(&mut *tx)
            .await?;
        add_activity(
            &mut *tx,
            Activity {
                task_id: t.id,
                actor: auth,
                ctx: &ctx,
                action: "progress_updated",
                summary: format!("更新进度至 {p}%：{}", brief(&note, 80)),
                field: Some("progress"),
                old_value: Some(json!(old_progress)),
                new_value: Some(json!(p)),
                content: Some(&note),
                metadata: json!({
                    "recordId": record_id,
                    "remainingWork": req.remaining_work.as_deref().unwrap_or("").trim(),
                    "issues": req.issues.as_deref().unwrap_or("").trim(),
                    "risks": req.risks.as_deref().unwrap_or("").trim(),
                    "estimatedCompletionAt": estimated.map(|d| d.format("%Y-%m-%d").to_string()),
                    "source": "sync",
                }),
            },
        )
        .await?;
        progress_recorded = true;
    }

    // --- artifacts from commits / test result / explicit list -------------------------
    let mut synced_artifacts: Vec<Value> = Vec::new();
    let mut added = 0usize;
    let mut updated = 0usize;

    for c in &req.commits {
        let cid = opt_s(&c.commit_id);
        if cid.is_empty() {
            return Err(validation("commits 中的提交记录缺少 commitId"));
        }
        let message = opt_s(&c.message);
        let files: Vec<String> = c.files.iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        let repo = {
            let r = opt_s(&c.repository);
            if r.is_empty() { repository.clone() } else { r }
        };
        let br = {
            let b = opt_s(&c.branch);
            if b.is_empty() { branch.clone() } else { b }
        };
        let short_hash: String = cid.chars().take(8).collect();
        let name = match trimmed(&c.name) {
            Some(n) => n,
            None => {
                let first = message.lines().next().unwrap_or("").trim().to_string();
                if first.is_empty() {
                    format!("提交 {short_hash}")
                } else {
                    format!("提交 {short_hash}：{}", brief(&first, 60))
                }
            }
        };
        let mut desc = message.clone();
        if !files.is_empty() {
            if !desc.is_empty() {
                desc.push('\n');
            }
            desc.push_str(&format!("变更文件：{}", files.join(", ")));
        }
        let dedupe_key = match non_empty(&c.artifact_key) {
            Some(k) => format!("key:{k}"),
            None => format!("commit:{}", cid.to_lowercase()),
        };
        let input = ArtifactInput {
            artifact_type: "code_commit".to_string(),
            name: name.clone(),
            description: desc,
            path_or_url: opt_s(&c.url),
            repository: repo,
            branch: br,
            commit_id: cid.clone(),
            version: String::new(),
            dedupe_key,
        };
        let (art, inserted) = sync_upsert(&mut *tx, &t, auth, &ctx, input).await?;
        if inserted { added += 1 } else { updated += 1 }
        synced_artifacts.push(art);
    }

    if let Some(tr) = &req.test_result {
        let has_content = non_empty(&tr.report_path).is_some()
            || non_empty(&tr.name).is_some()
            || non_empty(&tr.summary).is_some()
            || non_empty(&tr.command).is_some()
            || tr.passed.is_some();
        if has_content {
            let mut lines: Vec<String> = Vec::new();
            if let Some(s) = trimmed(&tr.summary) {
                lines.push(s);
            }
            if let Some(c) = trimmed(&tr.command) {
                lines.push(format!("执行命令：{c}"));
            }
            let mut stats: Vec<String> = Vec::new();
            if let Some(n) = tr.passed_count {
                stats.push(format!("通过 {n}"));
            }
            if let Some(n) = tr.failed_count {
                stats.push(format!("失败 {n}"));
            }
            if let Some(n) = tr.skipped_count {
                stats.push(format!("跳过 {n}"));
            }
            if !stats.is_empty() {
                lines.push(format!("结果统计：{}", stats.join("，")));
            }
            if let Some(p) = tr.passed {
                lines.push(format!("结论：{}", if p { "通过" } else { "未通过" }));
            }
            let default_name = match tr.passed {
                Some(true) => "测试报告（通过）",
                Some(false) => "测试报告（未通过）",
                None => "测试报告",
            };
            let name = trimmed(&tr.name).unwrap_or_else(|| default_name.to_string());
            let path = opt_s(&tr.report_path);
            let dedupe_key = make_dedupe_key(non_empty(&tr.artifact_key), "test_report", &name, &path, "");
            let input = ArtifactInput {
                artifact_type: "test_report".to_string(),
                name: name.clone(),
                description: lines.join("\n"),
                path_or_url: path.clone(),
                repository: repository.clone(),
                branch: branch.clone(),
                commit_id: String::new(),
                version: String::new(),
                dedupe_key,
            };
            let (art, inserted) = sync_upsert(&mut *tx, &t, auth, &ctx, input).await?;
            if inserted { added += 1 } else { updated += 1 }
            synced_artifacts.push(art);
        }
    }

    for a in &req.artifacts {
        let kind = match non_empty(&a.artifact_type) {
            Some(k) => {
                check_choice(k, ARTIFACT_TYPES, "type")?;
                k.to_string()
            }
            None => "other".to_string(),
        };
        let name = trimmed(&a.name).ok_or_else(|| validation("artifacts 中的产物缺少 name"))?;
        let path = opt_s(&a.path_or_url);
        let commit_id = opt_s(&a.commit_id);
        let explicit = non_empty(&a.artifact_key).or_else(|| non_empty(&a.dedupe_key));
        let dedupe_key = make_dedupe_key(explicit, &kind, &name, &path, &commit_id);
        let input = ArtifactInput {
            artifact_type: kind.clone(),
            name: name.clone(),
            description: opt_s(&a.description),
            path_or_url: path,
            repository: {
                let r = opt_s(&a.repository);
                if r.is_empty() { repository.clone() } else { r }
            },
            branch: {
                let b = opt_s(&a.branch);
                if b.is_empty() { branch.clone() } else { b }
            },
            commit_id,
            version: opt_s(&a.version),
            dedupe_key,
        };
        let (art, inserted) = sync_upsert(&mut *tx, &t, auth, &ctx, input).await?;
        let aid: Uuid = art["id"].as_str().and_then(|s| s.parse().ok()).unwrap_or_else(Uuid::nil);
        if let Some(s) = non_empty(&a.status) {
            check_choice(s, ARTIFACT_STATUSES, "status")?;
            if s != "active" {
                sqlx::query("UPDATE tm_task_artifacts SET status = $2, updated_at = now() WHERE id = $1")
                    .bind(aid)
                    .bind(s)
                    .execute(&mut *tx)
                    .await?;
                synced_artifacts.push(fetch_artifact(&mut *tx, aid).await?);
            } else {
                synced_artifacts.push(art);
            }
        } else {
            synced_artifacts.push(art);
        }
        if inserted { added += 1 } else { updated += 1 }
    }

    // --- partial updates of existing artifacts ----------------------------------------
    for u in &req.artifact_updates {
        let old = if let Some(aid_s) = non_empty(&u.artifact_id) {
            let aid: Uuid = aid_s.parse().map_err(|_| validation("artifactId 应为 UUID"))?;
            sqlx::query("SELECT * FROM tm_task_artifacts WHERE id = $1 AND task_id = $2")
                .bind(aid)
                .bind(t.id)
                .fetch_optional(&mut *tx)
                .await?
        } else if let Some(k) = non_empty(&u.artifact_key).or_else(|| non_empty(&u.dedupe_key)) {
            sqlx::query("SELECT * FROM tm_task_artifacts WHERE task_id = $1 AND (dedupe_key = $2 OR dedupe_key = $3)")
                .bind(t.id)
                .bind(format!("key:{k}"))
                .bind(k)
                .fetch_optional(&mut *tx)
                .await?
        } else {
            return Err(validation("artifactUpdates 的每一项需要 artifactId 或 artifactKey"));
        }
        .ok_or_else(|| not_found("artifactUpdates 中指定的研发产物不存在"))?;

        let aid: Uuid = old.get("id");
        let old_type: String = old.get("artifact_type");
        let old_name: String = old.get("name");
        let old_desc: String = old.get("description");
        let old_path: String = old.get("path_or_url");
        let old_repo: String = old.get("repository");
        let old_branch: String = old.get("branch");
        let old_commit: String = old.get("commit_id");
        let old_version: String = old.get("version");
        let old_status: String = old.get("status");

        let mut changed: Vec<&'static str> = Vec::new();
        let new_type = match non_empty(&u.artifact_type) {
            Some(v) => {
                check_choice(v, ARTIFACT_TYPES, "type")?;
                if v != old_type {
                    changed.push("type");
                }
                v.to_string()
            }
            None => old_type.clone(),
        };
        let new_name = match u.name.as_deref().map(str::trim) {
            Some("") => return Err(validation("产物名称 name 不能为空")),
            Some(s) => {
                if s != old_name {
                    changed.push("name");
                }
                s.to_string()
            }
            None => old_name.clone(),
        };
        let new_desc = match &u.description {
            Some(s) => {
                let v = s.trim().to_string();
                if v != old_desc {
                    changed.push("description");
                }
                v
            }
            None => old_desc.clone(),
        };
        let new_path = match &u.path_or_url {
            Some(s) => {
                let v = s.trim().to_string();
                if v != old_path {
                    changed.push("pathOrUrl");
                }
                v
            }
            None => old_path.clone(),
        };
        let new_repo = match &u.repository {
            Some(s) => {
                let v = s.trim().to_string();
                if v != old_repo {
                    changed.push("repository");
                }
                v
            }
            None => old_repo.clone(),
        };
        let new_branch = match &u.branch {
            Some(s) => {
                let v = s.trim().to_string();
                if v != old_branch {
                    changed.push("branch");
                }
                v
            }
            None => old_branch.clone(),
        };
        let new_commit = match &u.commit_id {
            Some(s) => {
                let v = s.trim().to_string();
                if v != old_commit {
                    changed.push("commitId");
                }
                v
            }
            None => old_commit.clone(),
        };
        let new_version = match &u.version {
            Some(s) => {
                let v = s.trim().to_string();
                if v != old_version {
                    changed.push("version");
                }
                v
            }
            None => old_version.clone(),
        };
        let new_status = match non_empty(&u.status) {
            Some(v) => {
                check_choice(v, ARTIFACT_STATUSES, "status")?;
                if v != old_status {
                    changed.push("status");
                }
                v.to_string()
            }
            None => old_status.clone(),
        };

        sqlx::query(
            "UPDATE tm_task_artifacts SET artifact_type = $2, name = $3, description = $4, path_or_url = $5, repository = $6, \
                branch = $7, commit_id = $8, version = $9, status = $10, updated_at = now(), last_synced_at = now(), \
                ai_session_id = COALESCE($11, ai_session_id), tool_name = COALESCE($12, tool_name) WHERE id = $1",
        )
        .bind(aid)
        .bind(&new_type)
        .bind(&new_name)
        .bind(&new_desc)
        .bind(&new_path)
        .bind(&new_repo)
        .bind(&new_branch)
        .bind(&new_commit)
        .bind(&new_version)
        .bind(&new_status)
        .bind(ctx.session_id.as_deref())
        .bind(ctx.tool_name.as_deref())
        .execute(&mut *tx)
        .await?;

        let summary = if changed.is_empty() {
            format!("同步研发产物：{}", brief(&new_name, 60))
        } else {
            format!("更新研发产物：{}（{}）", brief(&new_name, 60), changed.join("、"))
        };
        add_activity(
            &mut *tx,
            Activity {
                task_id: t.id,
                actor: auth,
                ctx: &ctx,
                action: "artifact_updated",
                summary,
                field: Some("artifacts"),
                old_value: None,
                new_value: None,
                content: None,
                metadata: json!({
                    "artifactId": aid,
                    "type": new_type,
                    "name": new_name,
                    "status": new_status,
                    "changed": changed,
                    "source": "sync",
                }),
            },
        )
        .await?;
        let art = fetch_artifact(&mut *tx, aid).await?;
        synced_artifacts.push(art);
        updated += 1;
    }

    // --- aggregate sync record --------------------------------------------------------
    let mut parts: Vec<String> = Vec::new();
    if claimed {
        parts.push("自动认领负责人".to_string());
    }
    if joined_participant {
        parts.push("加入参与人".to_string());
    }
    if progress_recorded {
        parts.push(format!("更新进度至 {}%", req.progress.unwrap_or(0)));
    }
    if added > 0 {
        parts.push(format!("新增产物 {added} 项"));
    }
    if updated > 0 {
        parts.push(format!("更新产物 {updated} 项"));
    }
    if parts.is_empty() {
        match &work_note {
            Some(w) => parts.push(format!("记录工作内容：{}", brief(w, 60))),
            None => parts.push("记录研发会话活动".to_string()),
        }
    }
    let sync_summary = format!("AI 同步研发进展：{}", parts.join("；"));
    let sync_content = work_note.clone().or_else(|| completed_work.clone());
    add_activity(
        &mut *tx,
        Activity {
            task_id: t.id,
            actor: auth,
            ctx: &ctx,
            action: "sync",
            summary: sync_summary,
            field: None,
            old_value: None,
            new_value: None,
            content: sync_content.as_deref(),
            metadata: json!({
                "sessionId": &session_id,
                "toolName": &tool_name,
                "claimed": claimed,
                "joinedAsParticipant": joined_participant,
                "progressUpdated": progress_recorded,
                "progress": req.progress,
                "artifactsAdded": added,
                "artifactsUpdated": updated,
                "pendingItems": req.pending_items.as_deref().map(str::trim).filter(|s| !s.is_empty()),
                "workNote": work_note,
                "remainingWork": req.remaining_work.as_deref().map(str::trim).filter(|s| !s.is_empty()),
                "issues": req.issues.as_deref().map(str::trim).filter(|s| !s.is_empty()),
                "risks": req.risks.as_deref().map(str::trim).filter(|s| !s.is_empty()),
                "estimatedCompletionAt": estimated.map(|d| d.format("%Y-%m-%d").to_string()),
                "repository": repository,
                "branch": branch,
            }),
        },
    )
    .await?;
    sqlx::query("UPDATE tm_tasks SET updated_at = now() WHERE id = $1").bind(t.id).execute(&mut *tx).await?;
    tx.commit().await?;

    let mut out = detail_by_id(st, auth, team, t.id).await?;
    out["sync"] = json!({
        "claimed": claimed,
        "joinedAsParticipant": joined_participant,
        "progressUpdated": progress_recorded,
        "artifactsAdded": added,
        "artifactsUpdated": updated,
        "artifacts": synced_artifacts,
        "sessionId": session_id,
        "toolName": tool_name,
    });
    Ok(out)
}
