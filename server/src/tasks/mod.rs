//! Research & development task management module.
//!
//! Single business service layer shared by the REST API (`/api/tasks.*`) and the MCP tools
//! (`tasks::mcp`). Workspace = existing `teams` table; users and roles come from the existing
//! authentication layer (`auth::Auth`).

use std::collections::HashMap;

use axum::{extract::State, http::StatusCode, Json};
use chrono::{DateTime, NaiveDate, Utc};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{FromRow, PgExecutor, PgPool, Row};
use uuid::Uuid;

use crate::{
    auth::Auth,
    error::{ok, ApiError, ApiResult},
    AppState,
};

mod artifact;
mod core;
pub mod mcp;
mod sync;

pub use artifact::*;
pub use core::*;
pub use sync::*;

// ---------------------------------------------------------------------------
// domain constants
// ---------------------------------------------------------------------------

pub const STATUSES: &[&str] = &["unassigned", "pending", "in_progress", "paused", "pending_review", "completed", "cancelled"];
pub const TASK_TYPES: &[&str] = &["requirement", "feature", "bugfix", "optimization", "testing", "other"];
pub const PRIORITIES: &[&str] = &["urgent", "high", "medium", "low"];
pub const ARTIFACT_TYPES: &[&str] =
    &["source_code", "code_commit", "tech_doc", "test_report", "config_file", "build_output", "other"];
pub const ARTIFACT_STATUSES: &[&str] = &["active", "deprecated", "removed"];

pub fn status_label(s: &str) -> &'static str {
    match s {
        "unassigned" => "待分配",
        "pending" => "待开始",
        "in_progress" => "进行中",
        "paused" => "已暂停",
        "pending_review" => "待验收",
        "completed" => "已完成",
        "cancelled" => "已取消",
        _ => "未知",
    }
}

pub fn priority_label(p: &str) -> &'static str {
    match p {
        "urgent" => "紧急",
        "high" => "高",
        "medium" => "中",
        "low" => "低",
        _ => "未知",
    }
}

pub fn type_label(t: &str) -> &'static str {
    match t {
        "requirement" => "需求",
        "feature" => "功能开发",
        "bugfix" => "缺陷修复",
        "optimization" => "技术优化",
        "testing" => "测试",
        "other" => "其他",
        _ => "未知",
    }
}

pub fn artifact_type_label(t: &str) -> &'static str {
    match t {
        "source_code" => "源代码",
        "code_commit" => "代码提交",
        "tech_doc" => "技术文档",
        "test_report" => "测试报告",
        "config_file" => "配置文件",
        "build_output" => "构建产物",
        _ => "其他交付文件",
    }
}

/// Short display name of a task (`TASK-0001 · title`).
pub fn task_label(task_no: &str, title: &str) -> String {
    format!("{task_no}（{title}）")
}

// ---------------------------------------------------------------------------
// errors & parsing helpers
// ---------------------------------------------------------------------------

pub fn validation(msg: impl Into<String>) -> ApiError {
    ApiError::bad_request(msg)
}

pub fn forbidden(msg: impl Into<String>) -> ApiError {
    ApiError::forbidden(msg)
}

pub fn not_found(msg: impl Into<String>) -> ApiError {
    ApiError::not_found(msg)
}

pub fn invalid_transition(msg: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, "invalid_transition", msg)
}

pub fn dependency_error(msg: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::CONFLICT, "dependency_not_met", msg)
}

pub fn parse_req<T: DeserializeOwned>(v: Value) -> ApiResult<T> {
    serde_json::from_value(v).map_err(|e| validation(format!("参数错误：{e}")))
}

pub fn check_choice(v: &str, allowed: &[&str], field: &str) -> ApiResult<()> {
    if allowed.contains(&v) {
        Ok(())
    } else {
        Err(validation(format!("{field} 的取值无效：{v}，可选值：{}", allowed.join(" / "))))
    }
}

pub fn parse_date(v: &str, field: &str) -> ApiResult<NaiveDate> {
    NaiveDate::parse_from_str(v.trim(), "%Y-%m-%d").map_err(|_| validation(format!("{field} 日期格式应为 YYYY-MM-DD")))
}

pub fn date_value(v: &Option<String>, field: &str) -> ApiResult<Option<NaiveDate>> {
    match v.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) => Ok(Some(parse_date(s, field)?)),
        None => Ok(None),
    }
}

/// `None` = field absent, `Some(None)` = clear, `Some(Some(d))` = set.
pub fn date_patch(v: &Option<String>, field: &str) -> ApiResult<Option<Option<NaiveDate>>> {
    match v {
        None => Ok(None),
        Some(s) if s.trim().is_empty() => Ok(Some(None)),
        Some(s) => Ok(Some(Some(parse_date(s, field)?))),
    }
}

pub fn trimmed(v: &Option<String>) -> Option<String> {
    v.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

/// `None` = field absent, `Some(None)` = clear, `Some(Some(x))` = set.
pub fn clearable(v: &Option<String>) -> Option<Option<String>> {
    v.as_ref().map(|s| {
        let t = s.trim();
        if t.is_empty() {
            None
        } else {
            Some(t.to_string())
        }
    })
}

// ---------------------------------------------------------------------------
// shared models
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, FromRow)]
pub struct ProjectRow {
    pub id: Uuid,
    pub team_id: Uuid,
    pub name: String,
    pub key: String,
    pub description: String,
    pub owner_id: Option<Uuid>,
    pub task_seq: i32,
    pub created_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub archived_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, FromRow)]
pub struct TaskRow {
    pub id: Uuid,
    pub team_id: Uuid,
    pub project_id: Uuid,
    pub task_no: String,
    pub external_no: Option<String>,
    pub title: String,
    pub task_type: String,
    pub description: String,
    pub business_rules: String,
    pub acceptance_criteria: String,
    pub delivery_requirements: String,
    pub status: String,
    pub priority: String,
    pub progress: i32,
    pub status_reason: Option<String>,
    pub parent_id: Option<Uuid>,
    pub created_by: Option<Uuid>,
    pub assignee_id: Option<Uuid>,
    pub reviewer_id: Option<Uuid>,
    pub planned_start_at: Option<NaiveDate>,
    pub planned_end_at: Option<NaiveDate>,
    pub actual_completed_at: Option<DateTime<Utc>>,
    pub archived_at: Option<DateTime<Utc>>,
    pub deleted_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub project_owner_id: Option<Uuid>,
    pub project_name: String,
    pub project_key: String,
}

impl TaskRow {
    pub fn project_owner(&self) -> Option<Uuid> {
        self.project_owner_id
    }
}

#[derive(Debug, Clone)]
pub struct ActorCtx {
    /// user | ai (an API key / MCP call) | system
    pub actor_type: &'static str,
    pub session_id: Option<String>,
    pub tool_name: Option<String>,
}

impl ActorCtx {
    pub fn from_auth(auth: &Auth) -> Self {
        Self {
            actor_type: if auth.key.is_some() { "ai" } else { "user" },
            session_id: None,
            tool_name: None,
        }
    }

    pub fn with_session(auth: &Auth, session_id: Option<&str>, tool_name: Option<&str>) -> Self {
        let mut ctx = Self::from_auth(auth);
        if let Some(s) = session_id.map(str::trim).filter(|s| !s.is_empty()) {
            ctx.session_id = Some(s.to_string());
            ctx.actor_type = "ai";
        }
        if let Some(t) = tool_name.map(str::trim).filter(|s| !s.is_empty()) {
            ctx.tool_name = Some(t.to_string());
            ctx.actor_type = "ai";
        }
        ctx
    }
}

pub struct Activity<'a> {
    pub task_id: Uuid,
    pub actor: &'a Auth,
    pub ctx: &'a ActorCtx,
    pub action: &'a str,
    pub summary: String,
    pub field: Option<&'a str>,
    pub old_value: Option<Value>,
    pub new_value: Option<Value>,
    pub content: Option<&'a str>,
    pub metadata: Value,
}

/// Inserts a timeline / audit record. Works inside a transaction (`&mut *tx`).
pub async fn add_activity<'e, E: PgExecutor<'e>>(exec: E, a: Activity<'_>) -> ApiResult<()> {
    sqlx::query(
        "INSERT INTO tm_task_activities (id, task_id, actor_id, actor_type, action, summary, field, old_value, new_value, content, metadata, session_id, tool_name) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)",
    )
    .bind(Uuid::new_v4())
    .bind(a.task_id)
    .bind(a.actor.user.id)
    .bind(a.ctx.actor_type)
    .bind(a.action)
    .bind(&a.summary)
    .bind(a.field)
    .bind(a.old_value)
    .bind(a.new_value)
    .bind(a.content)
    .bind(a.metadata)
    .bind(a.ctx.session_id.as_deref())
    .bind(a.ctx.tool_name.as_deref())
    .execute(exec)
    .await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// lookups
// ---------------------------------------------------------------------------

/// Resolve a workspace member by id, email, name or "me".
pub async fn resolve_user<'e, E: PgExecutor<'e>>(exec: E, team: Uuid, me: Uuid, r: &str) -> ApiResult<Uuid> {
    let r = r.trim();
    if r.is_empty() || r.eq_ignore_ascii_case("me") {
        return Ok(me);
    }
    let row: Option<(Uuid,)> = sqlx::query_as(
        "SELECT u.id FROM users u JOIN team_memberships m ON m.user_id = u.id AND m.team_id = $1 AND m.suspended_at IS NULL \
         WHERE u.suspended_at IS NULL AND (u.id::text = $2 OR lower(u.email) = lower($2) OR lower(u.name) = lower($2)) \
         ORDER BY (u.id::text = $2) DESC, u.created_at ASC LIMIT 1",
    )
    .bind(team)
    .bind(r)
    .fetch_optional(exec)
    .await?;
    row.map(|x| x.0)
        .ok_or_else(|| validation(format!("工作区中找不到成员：{r}（请使用用户 ID、邮箱或姓名）")))
}

/// Resolve a member reference; empty string means "not provided".
pub async fn resolve_user_opt<'e, E: PgExecutor<'e>>(
    exec: E,
    team: Uuid,
    me: Uuid,
    r: &Option<String>,
) -> ApiResult<Option<Uuid>> {
    match r.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(x) => Ok(Some(resolve_user(exec, team, me, x).await?)),
        None => Ok(None),
    }
}

pub async fn load_project<'e, E: PgExecutor<'e>>(exec: E, team: Uuid, r: &str) -> ApiResult<ProjectRow> {
    let r = r.trim();
    if r.is_empty() {
        return Err(validation("缺少项目 project"));
    }
    let row = sqlx::query_as::<_, ProjectRow>(
        "SELECT * FROM tm_projects WHERE team_id = $1 \
         AND (id::text = $2 OR lower(key) = lower($2) OR lower(name) = lower($2)) ORDER BY created_at LIMIT 1",
    )
    .bind(team)
    .bind(r)
    .fetch_optional(exec)
    .await?;
    row.ok_or_else(|| not_found(format!("项目不存在：{r}")))
}

pub async fn load_task<'e, E: PgExecutor<'e>>(exec: E, team: Uuid, r: &str, lock: bool) -> ApiResult<TaskRow> {
    let r = r.trim();
    if r.is_empty() {
        return Err(validation("缺少任务编号 id"));
    }
    let sql = format!(
        "SELECT t.*, p.owner_id AS project_owner_id, p.name AS project_name, p.key AS project_key \
         FROM tm_tasks t JOIN tm_projects p ON p.id = t.project_id \
         WHERE t.team_id = $1 AND t.deleted_at IS NULL \
         AND (t.id::text = $2 OR upper(t.task_no) = upper($2) OR upper(coalesce(t.external_no, '')) = upper($2)) \
         LIMIT 1 {}",
        if lock { "FOR UPDATE OF t" } else { "" }
    );
    let row = sqlx::query_as::<_, TaskRow>(&sql)
        .bind(team)
        .bind(r)
        .fetch_optional(exec)
        .await?;
    row.ok_or_else(|| not_found(format!("任务不存在：{r}")))
}

/// Load a task by UUID (used after mutations).
pub async fn load_task_by_id<'e, E: PgExecutor<'e>>(exec: E, team: Uuid, id: Uuid) -> ApiResult<TaskRow> {
    load_task(exec, team, &id.to_string(), false).await
}

pub fn ensure_writer(auth: &Auth) -> ApiResult<()> {
    auth.require_writer()
}

pub fn ensure_not_archived(t: &TaskRow) -> ApiResult<()> {
    if t.archived_at.is_some() {
        return Err(invalid_transition("任务已归档，请先取消归档后再操作"));
    }
    Ok(())
}

pub async fn is_collaborator<'e, E: PgExecutor<'e>>(exec: E, task_id: Uuid, user_id: Uuid) -> ApiResult<bool> {
    let (x,): (bool,) = sqlx::query_as("SELECT EXISTS(SELECT 1 FROM tm_task_collaborators WHERE task_id = $1 AND user_id = $2)")
        .bind(task_id)
        .bind(user_id)
        .fetch_one(exec)
        .await?;
    Ok(x)
}

pub async fn is_participant<'e, E: PgExecutor<'e>>(exec: E, task_id: Uuid, user_id: Uuid) -> ApiResult<bool> {
    let (x,): (bool,) = sqlx::query_as("SELECT EXISTS(SELECT 1 FROM tm_task_participants WHERE task_id = $1 AND user_id = $2)")
        .bind(task_id)
        .bind(user_id)
        .fetch_one(exec)
        .await?;
    Ok(x)
}

// ---------------------------------------------------------------------------
// permission policy (centralised)
// ---------------------------------------------------------------------------

pub struct Relation {
    pub is_collaborator: bool,
    pub is_participant: bool,
}

pub fn permissions(auth: &Auth, t: &TaskRow, rel: &Relation) -> Value {
    let me = auth.user.id;
    let writer = auth.can_write();
    let is_admin = auth.is_admin();
    let project_owner = t.project_owner_id == Some(me);
    let manage = is_admin || project_owner || t.created_by == Some(me);
    let can_edit = writer && (manage || t.assignee_id == Some(me));
    let can_assign = writer && manage;
    let can_progress = writer && (can_edit || rel.is_collaborator || rel.is_participant);
    let can_submit = writer && (can_edit || rel.is_participant);
    let can_review = writer
        && t.assignee_id != Some(me)
        && (t.reviewer_id == Some(me) || (t.reviewer_id.is_none() && (is_admin || project_owner)));
    json!({
        "canEdit": can_edit,
        "canAssign": can_assign,
        "canProgress": can_progress,
        "canSubmitReview": can_submit,
        "canReview": can_review,
        "canComment": writer,
        "canArchive": writer && manage,
        "canDelete": writer && (is_admin || t.created_by == Some(me)),
        "canTransition": can_edit,
    })
}

pub fn can_manage(auth: &Auth, t: &TaskRow) -> bool {
    auth.is_admin() || t.project_owner_id == Some(auth.user.id) || t.created_by == Some(auth.user.id)
}

pub fn can_edit(auth: &Auth, t: &TaskRow) -> bool {
    can_manage(auth, t) || t.assignee_id == Some(auth.user.id)
}

// ---------------------------------------------------------------------------
// task summary projection
// ---------------------------------------------------------------------------

/// `$1` must be bound to the current user id.
pub const SUMMARY_SELECT: &str = "SELECT t.id, t.team_id, t.task_no, t.external_no, t.title, t.task_type, t.priority, t.status, t.progress, \
    t.project_id, p.name AS project_name, p.key AS project_key, p.owner_id AS project_owner_id, \
    t.parent_id, pt.task_no AS parent_task_no, \
    t.created_by, cu.name AS created_by_name, \
    t.assignee_id, au.name AS assignee_name, \
    t.reviewer_id, ru.name AS reviewer_name, \
    t.planned_start_at, t.planned_end_at, t.actual_completed_at, t.archived_at, t.status_reason, \
    t.created_at, t.updated_at, \
    (t.planned_end_at IS NOT NULL AND t.planned_end_at < CURRENT_DATE AND t.status NOT IN ('completed', 'cancelled')) AS overdue, \
    (SELECT count(*) FROM tm_task_dependencies d JOIN tm_tasks dt ON dt.id = d.depends_on_id \
       WHERE d.task_id = t.id AND dt.status <> 'completed' AND dt.deleted_at IS NULL) AS blockers_count, \
    (SELECT count(*) FROM tm_tasks st WHERE st.parent_id = t.id AND st.deleted_at IS NULL) AS subtask_count, \
    EXISTS(SELECT 1 FROM tm_task_collaborators tc WHERE tc.task_id = t.id AND tc.user_id = $1) AS is_collaborator, \
    EXISTS(SELECT 1 FROM tm_task_participants tp WHERE tp.task_id = t.id AND tp.user_id = $1) AS is_participant \
    FROM tm_tasks t JOIN tm_projects p ON p.id = t.project_id \
    LEFT JOIN tm_tasks pt ON pt.id = t.parent_id \
    LEFT JOIN users cu ON cu.id = t.created_by \
    LEFT JOIN users au ON au.id = t.assignee_id \
    LEFT JOIN users ru ON ru.id = t.reviewer_id";

pub fn row_to_summary(auth: &Auth, r: &sqlx::postgres::PgRow) -> Value {
    let is_collab: bool = r.get("is_collaborator");
    let is_participant: bool = r.get("is_participant");
    let created_by: Option<Uuid> = r.get("created_by");
    let assignee_id: Option<Uuid> = r.get("assignee_id");
    let reviewer_id: Option<Uuid> = r.get("reviewer_id");
    let owner_id: Option<Uuid> = r.get("project_owner_id");
    let rel = Relation { is_collaborator: is_collab, is_participant };
    let team_id: Uuid = r.get("team_id");
    let mut v = json!({
        "id": r.get::<Uuid, _>("id"),
        "teamId": team_id,
        "taskNo": r.get::<String, _>("task_no"),
        "externalNo": r.get::<Option<String>, _>("external_no"),
        "title": r.get::<String, _>("title"),
        "type": r.get::<String, _>("task_type"),
        "priority": r.get::<String, _>("priority"),
        "status": r.get::<String, _>("status"),
        "progress": r.get::<i32, _>("progress"),
        "projectId": r.get::<Uuid, _>("project_id"),
        "projectName": r.get::<String, _>("project_name"),
        "projectKey": r.get::<String, _>("project_key"),
        "parentId": r.get::<Option<Uuid>, _>("parent_id"),
        "parentTaskNo": r.get::<Option<String>, _>("parent_task_no"),
        "createdBy": created_by,
        "createdByName": r.get::<Option<String>, _>("created_by_name"),
        "assigneeId": assignee_id,
        "assigneeName": r.get::<Option<String>, _>("assignee_name"),
        "reviewerId": reviewer_id,
        "reviewerName": r.get::<Option<String>, _>("reviewer_name"),
        "plannedStartAt": r.get::<Option<NaiveDate>, _>("planned_start_at"),
        "plannedEndAt": r.get::<Option<NaiveDate>, _>("planned_end_at"),
        "actualCompletedAt": r.get::<Option<DateTime<Utc>>, _>("actual_completed_at"),
        "archivedAt": r.get::<Option<DateTime<Utc>>, _>("archived_at"),
        "statusReason": r.get::<Option<String>, _>("status_reason"),
        "createdAt": r.get::<DateTime<Utc>, _>("created_at"),
        "updatedAt": r.get::<DateTime<Utc>, _>("updated_at"),
        "overdue": r.get::<bool, _>("overdue"),
        "blockersCount": r.get::<i64, _>("blockers_count"),
        "subtaskCount": r.get::<i64, _>("subtask_count"),
    });
    // permission evaluation needs a TaskRow-like view: build a lightweight one
    let pseudo = TaskRow {
        id: r.get("id"),
        team_id,
        project_id: r.get("project_id"),
        task_no: r.get("task_no"),
        external_no: None,
        title: String::new(),
        task_type: String::new(),
        description: String::new(),
        business_rules: String::new(),
        acceptance_criteria: String::new(),
        delivery_requirements: String::new(),
        status: r.get("status"),
        priority: String::new(),
        progress: 0,
        status_reason: None,
        parent_id: None,
        created_by,
        assignee_id,
        reviewer_id,
        planned_start_at: None,
        planned_end_at: None,
        actual_completed_at: None,
        archived_at: None,
        deleted_at: None,
        created_at: Utc::now(),
        updated_at: Utc::now(),
        project_owner_id: owner_id,
        project_name: String::new(),
        project_key: String::new(),
    };
    v["permissions"] = permissions(auth, &pseudo, &rel);
    v
}

// ---------------------------------------------------------------------------
// artifacts / reviews / progress / sessions projections
// ---------------------------------------------------------------------------

pub const ARTIFACT_SELECT: &str = "SELECT a.id, a.task_id, a.artifact_type, a.name, a.description, a.path_or_url, a.repository, a.branch, \
    a.commit_id, a.version, a.status, a.dedupe_key, a.created_by, u.name AS created_by_name, a.created_at, a.updated_at, \
    a.last_synced_at, a.ai_session_id, a.tool_name \
    FROM tm_task_artifacts a LEFT JOIN users u ON u.id = a.created_by";

pub fn artifact_json(r: &sqlx::postgres::PgRow) -> Value {
    json!({
        "id": r.get::<Uuid, _>("id"),
        "taskId": r.get::<Uuid, _>("task_id"),
        "type": r.get::<String, _>("artifact_type"),
        "typeLabel": artifact_type_label(&r.get::<String, _>("artifact_type")),
        "name": r.get::<String, _>("name"),
        "description": r.get::<String, _>("description"),
        "pathOrUrl": r.get::<String, _>("path_or_url"),
        "repository": r.get::<String, _>("repository"),
        "branch": r.get::<String, _>("branch"),
        "commitId": r.get::<String, _>("commit_id"),
        "version": r.get::<String, _>("version"),
        "status": r.get::<String, _>("status"),
        "createdBy": r.get::<Option<Uuid>, _>("created_by"),
        "createdByName": r.get::<Option<String>, _>("created_by_name"),
        "createdAt": r.get::<DateTime<Utc>, _>("created_at"),
        "updatedAt": r.get::<DateTime<Utc>, _>("updated_at"),
        "lastSyncedAt": r.get::<Option<DateTime<Utc>>, _>("last_synced_at"),
        "aiSessionId": r.get::<Option<String>, _>("ai_session_id"),
        "toolName": r.get::<Option<String>, _>("tool_name"),
    })
}

pub async fn list_artifacts(pool: &PgPool, task_id: Uuid, include_removed: bool) -> ApiResult<Vec<Value>> {
    let sql = format!(
        "{ARTIFACT_SELECT} WHERE a.task_id = $1 {} ORDER BY a.created_at ASC",
        if include_removed { "" } else { "AND a.status <> 'removed'" }
    );
    let rows = sqlx::query(&sql).bind(task_id).fetch_all(pool).await?;
    Ok(rows.iter().map(artifact_json).collect())
}

// ---------------------------------------------------------------------------
// task detail
// ---------------------------------------------------------------------------

pub async fn task_activities(pool: &PgPool, task_id: Uuid, action: Option<&str>, limit: i64, offset: i64) -> ApiResult<Vec<Value>> {
    let rows = sqlx::query(
        "SELECT a.id, a.actor_id, u.name AS actor_name, u.email AS actor_email, u.color AS actor_color, a.actor_type, a.action, a.summary, \
         a.field, a.old_value, a.new_value, a.content, a.metadata, a.session_id, a.tool_name, a.created_at \
         FROM tm_task_activities a LEFT JOIN users u ON u.id = a.actor_id \
         WHERE a.task_id = $1 AND ($2 = '' OR a.action = $2) \
         ORDER BY a.created_at DESC, a.id DESC LIMIT $3 OFFSET $4",
    )
    .bind(task_id)
    .bind(action.unwrap_or(""))
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .iter()
        .map(|r| {
            json!({
                "id": r.get::<Uuid, _>("id"),
                "taskId": task_id,
                "actorId": r.get::<Option<Uuid>, _>("actor_id"),
                "actorName": r.get::<Option<String>, _>("actor_name"),
                "actorEmail": r.get::<Option<String>, _>("actor_email"),
                "actorColor": r.get::<Option<String>, _>("actor_color"),
                "actorType": r.get::<String, _>("actor_type"),
                "action": r.get::<String, _>("action"),
                "summary": r.get::<String, _>("summary"),
                "field": r.get::<Option<String>, _>("field"),
                "oldValue": r.get::<Option<Value>, _>("old_value"),
                "newValue": r.get::<Option<Value>, _>("new_value"),
                "content": r.get::<Option<String>, _>("content"),
                "metadata": r.get::<Value, _>("metadata"),
                "sessionId": r.get::<Option<String>, _>("session_id"),
                "toolName": r.get::<Option<String>, _>("tool_name"),
                "createdAt": r.get::<DateTime<Utc>, _>("created_at"),
            })
        })
        .collect())
}

pub fn review_json(r: &sqlx::postgres::PgRow) -> Value {
    json!({
        "id": r.get::<Uuid, _>("id"),
        "taskId": r.get::<Uuid, _>("task_id"),
        "round": r.get::<i32, _>("round"),
        "submitterId": r.get::<Option<Uuid>, _>("submitter_id"),
        "submitterName": r.get::<Option<String>, _>("submitter_name"),
        "submittedAt": r.get::<DateTime<Utc>, _>("submitted_at"),
        "deliveryNote": r.get::<String, _>("delivery_note"),
        "deliverables": r.get::<Value, _>("deliverables"),
        "status": r.get::<String, _>("status"),
        "reviewerId": r.get::<Option<Uuid>, _>("reviewer_id"),
        "reviewerName": r.get::<Option<String>, _>("reviewer_name"),
        "reviewedAt": r.get::<Option<DateTime<Utc>>, _>("reviewed_at"),
        "conclusion": r.get::<Option<String>, _>("conclusion"),
        "comment": r.get::<Option<String>, _>("comment"),
        "criteriaResults": r.get::<Option<Value>, _>("criteria_results"),
    })
}

pub const REVIEW_SELECT: &str = "SELECT rv.id, rv.task_id, rv.round, rv.submitter_id, su.name AS submitter_name, rv.submitted_at, rv.delivery_note, \
    rv.deliverables, rv.status, rv.reviewer_id, ru.name AS reviewer_name, rv.reviewed_at, rv.conclusion, rv.comment, rv.criteria_results, rv.session_id \
    FROM tm_task_reviews rv LEFT JOIN users su ON su.id = rv.submitter_id LEFT JOIN users ru ON ru.id = rv.reviewer_id";

pub async fn task_reviews(pool: &PgPool, task_id: Uuid) -> ApiResult<Vec<Value>> {
    let rows = sqlx::query(&format!("{REVIEW_SELECT} WHERE rv.task_id = $1 ORDER BY rv.round DESC, rv.submitted_at DESC"))
        .bind(task_id)
        .fetch_all(pool)
        .await?;
    Ok(rows.iter().map(review_json).collect())
}

pub async fn task_progress(pool: &PgPool, task_id: Uuid) -> ApiResult<Vec<Value>> {
    let rows = sqlx::query(
        "SELECT p.id, p.task_id, p.progress, p.completed_work, p.remaining_work, p.issues, p.risks, p.estimated_completion_at, \
         p.session_id, p.reported_by, u.name AS reported_by_name, p.created_at \
         FROM tm_task_progress p LEFT JOIN users u ON u.id = p.reported_by WHERE p.task_id = $1 ORDER BY p.created_at DESC",
    )
    .bind(task_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .iter()
        .map(|r| {
            json!({
                "id": r.get::<Uuid, _>("id"),
                "taskId": r.get::<Uuid, _>("task_id"),
                "progress": r.get::<i32, _>("progress"),
                "completedWork": r.get::<String, _>("completed_work"),
                "remainingWork": r.get::<String, _>("remaining_work"),
                "issues": r.get::<String, _>("issues"),
                "risks": r.get::<String, _>("risks"),
                "estimatedCompletionAt": r.get::<Option<NaiveDate>, _>("estimated_completion_at"),
                "sessionId": r.get::<Option<String>, _>("session_id"),
                "reportedBy": r.get::<Option<Uuid>, _>("reported_by"),
                "reportedByName": r.get::<Option<String>, _>("reported_by_name"),
                "createdAt": r.get::<DateTime<Utc>, _>("created_at"),
            })
        })
        .collect())
}

pub async fn task_sessions(pool: &PgPool, task_id: Uuid) -> ApiResult<Vec<Value>> {
    let rows = sqlx::query(
        "SELECT s.id, s.task_id, s.user_id, u.name AS user_name, u.email AS user_email, s.tool_name, s.session_id, s.repository, s.branch, \
         s.status, s.started_at, s.last_active_at \
         FROM tm_task_sessions s JOIN users u ON u.id = s.user_id WHERE s.task_id = $1 ORDER BY s.last_active_at DESC",
    )
    .bind(task_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .iter()
        .map(|r| {
            json!({
                "id": r.get::<Uuid, _>("id"),
                "taskId": r.get::<Uuid, _>("task_id"),
                "userId": r.get::<Uuid, _>("user_id"),
                "userName": r.get::<String, _>("user_name"),
                "userEmail": r.get::<String, _>("user_email"),
                "toolName": r.get::<String, _>("tool_name"),
                "sessionId": r.get::<String, _>("session_id"),
                "repository": r.get::<String, _>("repository"),
                "branch": r.get::<String, _>("branch"),
                "status": r.get::<String, _>("status"),
                "startedAt": r.get::<DateTime<Utc>, _>("started_at"),
                "lastActiveAt": r.get::<DateTime<Utc>, _>("last_active_at"),
            })
        })
        .collect())
}

/// Full task detail: task fields, related entities, timeline and the caller's permissions.
pub async fn detail_by_id(st: &AppState, auth: &Auth, team: Uuid, id: Uuid) -> ApiResult<Value> {
    let t = load_task_by_id(&st.db, team, id).await?;
    let sql = format!("{SUMMARY_SELECT} WHERE t.team_id = $2 AND t.id = $3");
    let row = sqlx::query(&sql)
        .bind(auth.user.id)
        .bind(team)
        .bind(id)
        .fetch_one(&st.db)
        .await?;
    let mut out = row_to_summary(auth, &row);
    out["description"] = json!(t.description);
    out["businessRules"] = json!(t.business_rules);
    out["acceptanceCriteria"] = json!(t.acceptance_criteria);
    out["deliveryRequirements"] = json!(t.delivery_requirements);
    out["project"] = json!({
        "id": t.project_id,
        "teamId": team,
        "name": t.project_name,
        "key": t.project_key,
        "ownerId": t.project_owner_id,
    });

    let collaborators: Vec<Value> = sqlx::query(
        "SELECT u.id, u.name, u.email, u.color, c.added_at FROM tm_task_collaborators c JOIN users u ON u.id = c.user_id \
         WHERE c.task_id = $1 ORDER BY u.name",
    )
    .bind(id)
    .fetch_all(&st.db)
    .await?
    .iter()
    .map(|r| {
        json!({
            "id": r.get::<Uuid, _>("id"),
            "name": r.get::<String, _>("name"),
            "email": r.get::<String, _>("email"),
            "color": r.get::<String, _>("color"),
            "addedAt": r.get::<DateTime<Utc>, _>("added_at"),
        })
    })
    .collect();

    let participants: Vec<Value> = sqlx::query(
        "SELECT u.id, u.name, u.email, u.color, p.first_joined_at, p.last_joined_at, p.session_refs \
         FROM tm_task_participants p JOIN users u ON u.id = p.user_id WHERE p.task_id = $1 ORDER BY p.first_joined_at",
    )
    .bind(id)
    .fetch_all(&st.db)
    .await?
    .iter()
    .map(|r| {
        json!({
            "id": r.get::<Uuid, _>("id"),
            "name": r.get::<String, _>("name"),
            "email": r.get::<String, _>("email"),
            "color": r.get::<String, _>("color"),
            "firstJoinedAt": r.get::<DateTime<Utc>, _>("first_joined_at"),
            "lastJoinedAt": r.get::<DateTime<Utc>, _>("last_joined_at"),
            "sessionRefs": r.get::<Value, _>("session_refs"),
        })
    })
    .collect();

    let dependencies: Vec<Value> = sqlx::query(
        "SELECT d.id, d.task_no, d.title, d.status, d.progress, d.assignee_id, au.name AS assignee_name \
         FROM tm_task_dependencies x JOIN tm_tasks d ON d.id = x.depends_on_id \
         LEFT JOIN users au ON au.id = d.assignee_id \
         WHERE x.task_id = $1 AND d.deleted_at IS NULL ORDER BY d.task_no",
    )
    .bind(id)
    .fetch_all(&st.db)
    .await?
    .iter()
    .map(|r| {
        let status: String = r.get("status");
        json!({
            "id": r.get::<Uuid, _>("id"),
            "taskNo": r.get::<String, _>("task_no"),
            "title": r.get::<String, _>("title"),
            "status": status,
            "statusLabel": status_label(&status),
            "progress": r.get::<i32, _>("progress"),
            "assigneeId": r.get::<Option<Uuid>, _>("assignee_id"),
            "assigneeName": r.get::<Option<String>, _>("assignee_name"),
            "completed": status == "completed",
        })
    })
    .collect();

    let dependents: Vec<Value> = sqlx::query(
        "SELECT d.id, d.task_no, d.title, d.status FROM tm_task_dependencies x JOIN tm_tasks d ON d.id = x.task_id \
         WHERE x.depends_on_id = $1 AND d.deleted_at IS NULL ORDER BY d.task_no",
    )
    .bind(id)
    .fetch_all(&st.db)
    .await?
    .iter()
    .map(|r| {
        let status: String = r.get("status");
        json!({
            "id": r.get::<Uuid, _>("id"),
            "taskNo": r.get::<String, _>("task_no"),
            "title": r.get::<String, _>("title"),
            "status": status,
            "statusLabel": status_label(&status),
        })
    })
    .collect();

    let subtasks_sql = format!("{SUMMARY_SELECT} WHERE t.team_id = $2 AND t.parent_id = $3 AND t.deleted_at IS NULL ORDER BY t.task_no");
    let subtasks: Vec<Value> = sqlx::query(&subtasks_sql)
        .bind(auth.user.id)
        .bind(team)
        .bind(id)
        .fetch_all(&st.db)
        .await?
        .iter()
        .map(|r| row_to_summary(auth, r))
        .collect();

    let progress = task_progress(&st.db, id).await?;
    let reviews = task_reviews(&st.db, id).await?;
    let artifacts = list_artifacts(&st.db, id, true).await?;
    let sessions = task_sessions(&st.db, id).await?;
    let activities = task_activities(&st.db, id, None, 200, 0).await?;

    out["collaborators"] = json!(collaborators);
    out["participants"] = json!(participants);
    out["dependencies"] = json!(dependencies);
    out["dependents"] = json!(dependents);
    out["subtasks"] = json!(subtasks);
    out["progressRecords"] = json!(progress);
    out["reviews"] = json!(reviews);
    out["artifacts"] = json!(artifacts);
    out["sessions"] = json!(sessions);
    out["timeline"] = json!(activities);
    out["activities"] = json!(activities);
    Ok(out)
}

pub async fn user_name<'e, E: PgExecutor<'e>>(exec: E, id: Option<Uuid>) -> String {
    match id {
        Some(u) => sqlx::query_scalar::<_, String>("SELECT name FROM users WHERE id = $1")
            .bind(u)
            .fetch_optional(exec)
            .await
            .ok()
            .flatten()
            .unwrap_or_else(|| u.to_string()),
        None => "未指定".to_string(),
    }
}

/// Summary of one task for the given caller.
pub async fn summary_by_id(st: &AppState, auth: &Auth, team: Uuid, id: Uuid) -> ApiResult<Value> {
    let sql = format!("{SUMMARY_SELECT} WHERE t.team_id = $2 AND t.id = $3");
    let row = sqlx::query(&sql)
        .bind(auth.user.id)
        .bind(team)
        .bind(id)
        .fetch_one(&st.db)
        .await?;
    Ok(row_to_summary(auth, &row))
}

pub async fn refreshed(st: &AppState, auth: &Auth, team: Uuid, id: Uuid) -> ApiResult<Value> {
    detail_by_id(st, auth, team, id).await
}

// ---------------------------------------------------------------------------
// projects
// ---------------------------------------------------------------------------

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ProjectListReq {
    include_archived: Option<bool>,
}

pub async fn project_list(st: &AppState, auth: &Auth, args: Value) -> ApiResult<Value> {
    let req: ProjectListReq = parse_req(args)?;
    let team = auth.team()?;
    let include_archived = req.include_archived.unwrap_or(false);
    let rows = sqlx::query(
        "SELECT p.*, u.name AS owner_name, \
         (SELECT count(*) FROM tm_tasks t WHERE t.project_id = p.id AND t.deleted_at IS NULL AND t.archived_at IS NULL) AS task_count, \
         (SELECT count(*) FROM tm_tasks t WHERE t.project_id = p.id AND t.deleted_at IS NULL AND t.archived_at IS NULL \
            AND t.status NOT IN ('completed', 'cancelled')) AS open_count \
         FROM tm_projects p LEFT JOIN users u ON u.id = p.owner_id \
         WHERE p.team_id = $1 AND ($2 OR p.archived_at IS NULL) ORDER BY p.created_at",
    )
    .bind(team)
    .bind(include_archived)
    .fetch_all(&st.db)
    .await?;
    let items: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "id": r.get::<Uuid, _>("id"),
                "teamId": r.get::<Uuid, _>("team_id"),
                "name": r.get::<String, _>("name"),
                "key": r.get::<String, _>("key"),
                "description": r.get::<String, _>("description"),
                "ownerId": r.get::<Option<Uuid>, _>("owner_id"),
                "ownerName": r.get::<Option<String>, _>("owner_name"),
                "createdBy": r.get::<Option<Uuid>, _>("created_by"),
                "taskSeq": r.get::<i32, _>("task_seq"),
                "taskCount": r.get::<i64, _>("task_count"),
                "openCount": r.get::<i64, _>("open_count"),
                "archivedAt": r.get::<Option<DateTime<Utc>>, _>("archived_at"),
                "createdAt": r.get::<DateTime<Utc>, _>("created_at"),
                "updatedAt": r.get::<DateTime<Utc>, _>("updated_at"),
            })
        })
        .collect();
    Ok(json!(items))
}

fn normalize_project_key(raw: &str) -> String {
    raw.trim().to_uppercase().chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(12).collect()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProjectCreateReq {
    name: String,
    key: Option<String>,
    description: Option<String>,
    owner_id: Option<String>,
}

async fn project_key_exists(st: &AppState, team: Uuid, key: &str) -> ApiResult<bool> {
    let (x,): (bool,) = sqlx::query_as("SELECT EXISTS(SELECT 1 FROM tm_projects WHERE team_id = $1 AND upper(key) = upper($2))")
        .bind(team)
        .bind(key)
        .fetch_one(&st.db)
        .await?;
    Ok(x)
}

pub async fn project_create(st: &AppState, auth: &Auth, args: Value) -> ApiResult<Value> {
    ensure_writer(auth)?;
    let team = auth.team()?;
    let req: ProjectCreateReq = parse_req(args)?;
    let name = req.name.trim().to_string();
    if name.is_empty() {
        return Err(validation("项目名称不能为空"));
    }
    let owner_id = match req.owner_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(x) => Some(resolve_user(&st.db, team, auth.user.id, x).await?),
        None => Some(auth.user.id),
    };
    let explicit = req.key.as_deref().map(normalize_project_key).filter(|s| !s.is_empty());
    let key = match explicit {
        Some(k) => {
            if k.len() < 2 {
                return Err(validation("项目编号至少 2 个字符（字母/数字）"));
            }
            if project_key_exists(st, team, &k).await? {
                return Err(validation(format!("项目编号已存在：{k}")));
            }
            k
        }
        None => {
            let mut base: String = name.to_uppercase().chars().filter(|c| c.is_ascii_alphanumeric()).take(6).collect();
            if base.len() < 2 {
                base = "PRJ".to_string();
            }
            let mut candidate = base.clone();
            let mut n = 2;
            while project_key_exists(st, team, &candidate).await? {
                let suffix = n.to_string();
                candidate = format!("{}{}", &base[..base.len().min(6 - suffix.len().max(1))], suffix);
                n += 1;
                if n > 999 {
                    return Err(validation("无法生成唯一项目编号，请手动指定 key"));
                }
            }
            candidate
        }
    };
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO tm_projects (id, team_id, name, key, description, owner_id, created_by) VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(id)
    .bind(team)
    .bind(&name)
    .bind(&key)
    .bind(req.description.unwrap_or_default().trim().to_string())
    .bind(owner_id)
    .bind(auth.user.id)
    .execute(&st.db)
    .await?;
    project_json_by_id(st, team, id).await
}

async fn project_json_by_id(st: &AppState, team: Uuid, id: Uuid) -> ApiResult<Value> {
    let r = sqlx::query(
        "SELECT p.*, u.name AS owner_name, \
         (SELECT count(*) FROM tm_tasks t WHERE t.project_id = p.id AND t.deleted_at IS NULL AND t.archived_at IS NULL) AS task_count, \
         (SELECT count(*) FROM tm_tasks t WHERE t.project_id = p.id AND t.deleted_at IS NULL AND t.archived_at IS NULL \
            AND t.status NOT IN ('completed', 'cancelled')) AS open_count \
         FROM tm_projects p LEFT JOIN users u ON u.id = p.owner_id WHERE p.team_id = $1 AND p.id = $2",
    )
    .bind(team)
    .bind(id)
    .fetch_optional(&st.db)
    .await?
    .ok_or_else(|| not_found("项目不存在"))?;
    Ok(json!({
        "id": r.get::<Uuid, _>("id"),
        "teamId": r.get::<Uuid, _>("team_id"),
        "name": r.get::<String, _>("name"),
        "key": r.get::<String, _>("key"),
        "description": r.get::<String, _>("description"),
        "ownerId": r.get::<Option<Uuid>, _>("owner_id"),
        "ownerName": r.get::<Option<String>, _>("owner_name"),
        "createdBy": r.get::<Option<Uuid>, _>("created_by"),
        "taskSeq": r.get::<i32, _>("task_seq"),
        "taskCount": r.get::<i64, _>("task_count"),
        "openCount": r.get::<i64, _>("open_count"),
        "archivedAt": r.get::<Option<DateTime<Utc>>, _>("archived_at"),
        "createdAt": r.get::<DateTime<Utc>, _>("created_at"),
        "updatedAt": r.get::<DateTime<Utc>, _>("updated_at"),
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProjectUpdateReq {
    id: String,
    name: Option<String>,
    description: Option<String>,
    owner_id: Option<String>,
    archived: Option<bool>,
}

pub async fn project_update(st: &AppState, auth: &Auth, args: Value) -> ApiResult<Value> {
    ensure_writer(auth)?;
    let team = auth.team()?;
    let req: ProjectUpdateReq = parse_req(args)?;
    let mut p = load_project(&st.db, team, &req.id).await?;
    if !(auth.is_admin() || p.owner_id == Some(auth.user.id) || p.created_by == Some(auth.user.id)) {
        return Err(forbidden("只有工作区管理员、项目负责人或项目创建人可以修改项目"));
    }
    if let Some(n) = req.name {
        let n = n.trim().to_string();
        if n.is_empty() {
            return Err(validation("项目名称不能为空"));
        }
        p.name = n;
    }
    if let Some(d) = req.description {
        p.description = d.trim().to_string();
    }
    if let Some(o) = req.owner_id {
        let t = o.trim();
        p.owner_id = if t.is_empty() { None } else { Some(resolve_user(&st.db, team, auth.user.id, t).await?) };
    }
    if let Some(a) = req.archived {
        p.archived_at = if a { Some(Utc::now()) } else { None };
    }
    sqlx::query(
        "UPDATE tm_projects SET name = $3, description = $4, owner_id = $5, archived_at = $6, updated_at = now() WHERE team_id = $1 AND id = $2",
    )
    .bind(team)
    .bind(p.id)
    .bind(&p.name)
    .bind(&p.description)
    .bind(p.owner_id)
    .bind(p.archived_at)
    .execute(&st.db)
    .await?;
    project_json_by_id(st, team, p.id).await
}

// ---------------------------------------------------------------------------
// dashboard / statistics
// ---------------------------------------------------------------------------

async fn personal_count(pool: &PgPool, me: Uuid, team: Uuid, extra: &str) -> ApiResult<i64> {
    let sql = format!(
        "SELECT count(*) FROM tm_tasks t WHERE t.team_id = $2 AND t.deleted_at IS NULL AND t.archived_at IS NULL AND ({extra})"
    );
    let (n,): (i64,) = sqlx::query_as(&sql).bind(me).bind(team).fetch_one(pool).await?;
    Ok(n)
}

fn involvement_sql() -> &'static str {
    "(t.assignee_id = $1 OR EXISTS(SELECT 1 FROM tm_task_collaborators c WHERE c.task_id = t.id AND c.user_id = $1) \
      OR EXISTS(SELECT 1 FROM tm_task_participants p WHERE p.task_id = t.id AND p.user_id = $1))"
}

async fn personal_list(pool: &PgPool, auth: &Auth, team: Uuid, extra: &str, order: &str, limit: i64) -> ApiResult<Vec<Value>> {
    let sql = format!(
        "{SUMMARY_SELECT} WHERE t.team_id = $2 AND t.deleted_at IS NULL AND t.archived_at IS NULL AND ({extra}) ORDER BY {order} LIMIT $3"
    );
    let rows = sqlx::query(&sql)
        .bind(auth.user.id)
        .bind(team)
        .bind(limit)
        .fetch_all(pool)
        .await?;
    Ok(rows.iter().map(|r| row_to_summary(auth, r)).collect())
}

pub async fn dashboard(st: &AppState, auth: &Auth, args: Value) -> ApiResult<Value> {
    let team = auth.team()?;
    let me = auth.user.id;
    let project_ref = args
        .get("projectId")
        .or_else(|| args.get("project"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let project_filter: Option<Uuid> = match &project_ref {
        Some(r) => Some(load_project(&st.db, team, r).await?.id),
        None => None,
    };

    // ---- personal dimension ----
    let created = personal_list(&st.db, auth, team, "t.created_by = $1", "t.created_at DESC", 10).await?;
    let assigned = personal_list(&st.db, auth, team, "t.assignee_id = $1", "t.planned_end_at ASC NULLS LAST, t.updated_at DESC", 10).await?;
    let participating_cond = format!(
        "(t.assignee_id IS DISTINCT FROM $1) AND (EXISTS(SELECT 1 FROM tm_task_collaborators c WHERE c.task_id = t.id AND c.user_id = $1) \
         OR EXISTS(SELECT 1 FROM tm_task_participants p WHERE p.task_id = t.id AND p.user_id = $1))"
    );
    let participating = personal_list(&st.db, auth, team, &participating_cond, "t.updated_at DESC", 10).await?;
    let pending_review = personal_list(&st.db, auth, team, "t.reviewer_id = $1 AND t.status = 'pending_review'", "t.updated_at DESC", 10).await?;
    let due_soon_cond = format!(
        "t.planned_end_at BETWEEN CURRENT_DATE AND CURRENT_DATE + 7 AND t.status NOT IN ('completed', 'cancelled') AND {}",
        involvement_sql()
    );
    let due_soon = personal_list(&st.db, auth, team, &due_soon_cond, "t.planned_end_at ASC", 10).await?;
    let overdue_cond = format!(
        "t.planned_end_at IS NOT NULL AND t.planned_end_at < CURRENT_DATE AND t.status NOT IN ('completed', 'cancelled') AND {}",
        involvement_sql()
    );
    let overdue = personal_list(&st.db, auth, team, &overdue_cond, "t.planned_end_at ASC", 10).await?;

    let created_count = personal_count(&st.db, me, team, "t.created_by = $1").await?;
    let assigned_count = personal_count(&st.db, me, team, "t.assignee_id = $1").await?;
    let participating_count = personal_count(&st.db, me, team, &participating_cond).await?;
    let pending_review_count =
        personal_count(&st.db, me, team, "t.reviewer_id = $1 AND t.status = 'pending_review'").await?;
    let due_soon_count = personal_count(&st.db, me, team, &due_soon_cond).await?;
    let overdue_count = personal_count(&st.db, me, team, &overdue_cond).await?;
    let in_progress_count =
        personal_count(&st.db, me, team, "t.assignee_id = $1 AND t.status = 'in_progress'").await?;
    let completed_count = personal_count(&st.db, me, team, "t.assignee_id = $1 AND t.status = 'completed'").await?;

    let personal = json!({
        "userId": me,
        "createdCount": created_count,
        "assignedCount": assigned_count,
        "participatingCount": participating_count,
        "pendingReviewCount": pending_review_count,
        "dueSoonCount": due_soon_count,
        "overdueCount": overdue_count,
        "inProgressCount": in_progress_count,
        "completedCount": completed_count,
        "created": created,
        "assigned": assigned,
        "participating": participating,
        "pendingReview": pending_review,
        "dueSoon": due_soon,
        "overdue": overdue,
    });

    // ---- project dimension ----
    let proj_rows = sqlx::query(
        "SELECT p.id, p.team_id, p.created_by, p.name, p.key, p.description, p.owner_id, u.name AS owner_name, \
         count(t.id) FILTER (WHERE t.deleted_at IS NULL AND t.archived_at IS NULL) AS total, \
         count(t.id) FILTER (WHERE t.status = 'unassigned') AS unassigned, \
         count(t.id) FILTER (WHERE t.status = 'pending') AS pending, \
         count(t.id) FILTER (WHERE t.status = 'in_progress') AS in_progress, \
         count(t.id) FILTER (WHERE t.status = 'paused') AS paused, \
         count(t.id) FILTER (WHERE t.status = 'pending_review') AS pending_review, \
         count(t.id) FILTER (WHERE t.status = 'completed') AS completed, \
         count(t.id) FILTER (WHERE t.status = 'cancelled') AS cancelled, \
         count(t.id) FILTER (WHERE t.planned_end_at IS NOT NULL AND t.planned_end_at < CURRENT_DATE AND t.status NOT IN ('completed', 'cancelled')) AS overdue \
         FROM tm_projects p LEFT JOIN users u ON u.id = p.owner_id \
         LEFT JOIN tm_tasks t ON t.project_id = p.id AND t.deleted_at IS NULL AND t.archived_at IS NULL \
         WHERE p.team_id = $1 AND p.archived_at IS NULL AND ($2::uuid IS NULL OR p.id = $2) \
         GROUP BY p.id, u.name ORDER BY p.created_at",
    )
    .bind(team)
    .bind(project_filter)
    .fetch_all(&st.db)
    .await?;

    let prio_rows = sqlx::query(
        "SELECT project_id, priority, count(*) AS c FROM tm_tasks WHERE team_id = $1 AND deleted_at IS NULL AND archived_at IS NULL \
         AND ($2::uuid IS NULL OR project_id = $2) GROUP BY project_id, priority",
    )
    .bind(team)
    .bind(project_filter)
    .fetch_all(&st.db)
    .await?;
    let type_rows = sqlx::query(
        "SELECT project_id, task_type, count(*) AS c FROM tm_tasks WHERE team_id = $1 AND deleted_at IS NULL AND archived_at IS NULL \
         AND ($2::uuid IS NULL OR project_id = $2) GROUP BY project_id, task_type",
    )
    .bind(team)
    .bind(project_filter)
    .fetch_all(&st.db)
    .await?;
    let member_rows = sqlx::query(
        "SELECT t.project_id, t.assignee_id, u.name, u.color, count(*) AS total, \
         count(*) FILTER (WHERE t.status = 'in_progress') AS in_progress, \
         count(*) FILTER (WHERE t.status = 'pending_review') AS pending_review, \
         count(*) FILTER (WHERE t.status = 'completed') AS completed, \
         count(*) FILTER (WHERE t.planned_end_at IS NOT NULL AND t.planned_end_at < CURRENT_DATE AND t.status NOT IN ('completed', 'cancelled')) AS overdue \
         FROM tm_tasks t JOIN users u ON u.id = t.assignee_id \
         WHERE t.team_id = $1 AND t.deleted_at IS NULL AND t.archived_at IS NULL AND t.assignee_id IS NOT NULL \
           AND ($2::uuid IS NULL OR t.project_id = $2) \
         GROUP BY t.project_id, t.assignee_id, u.name, u.color ORDER BY u.name",
    )
    .bind(team)
    .bind(project_filter)
    .fetch_all(&st.db)
    .await?;

    let mut prio_map: HashMap<Uuid, HashMap<String, i64>> = HashMap::new();
    for r in &prio_rows {
        prio_map.entry(r.get::<Uuid, _>("project_id")).or_default().insert(r.get::<String, _>("priority"), r.get::<i64, _>("c"));
    }
    let mut type_map: HashMap<Uuid, HashMap<String, i64>> = HashMap::new();
    for r in &type_rows {
        type_map.entry(r.get::<Uuid, _>("project_id")).or_default().insert(r.get::<String, _>("task_type"), r.get::<i64, _>("c"));
    }
    let mut member_map: HashMap<Uuid, Vec<Value>> = HashMap::new();
    for r in &member_rows {
        member_map.entry(r.get::<Uuid, _>("project_id")).or_default().push(json!({
            "userId": r.get::<Uuid, _>("assignee_id"),
            "name": r.get::<String, _>("name"),
            "color": r.get::<String, _>("color"),
            "total": r.get::<i64, _>("total"),
            "inProgress": r.get::<i64, _>("in_progress"),
            "pendingReview": r.get::<i64, _>("pending_review"),
            "completed": r.get::<i64, _>("completed"),
            "overdue": r.get::<i64, _>("overdue"),
        }));
    }

    let projects: Vec<Value> = proj_rows
        .iter()
        .map(|r| {
            let id: Uuid = r.get("id");
            let total: i64 = r.get("total");
            let completed: i64 = r.get("completed");
            let cancelled: i64 = r.get("cancelled");
            let active = total - cancelled;
            let rate = if active > 0 { ((completed as f64) * 1000.0 / active as f64).round() / 10.0 } else { 0.0 };
            let prios = prio_map.get(&id).cloned().unwrap_or_default();
            let types = type_map.get(&id).cloned().unwrap_or_default();
            let by_priority: Value = PRIORITIES
                .iter()
                .map(|p| (p.to_string(), json!(prios.get(*p).copied().unwrap_or(0))))
                .collect::<serde_json::Map<String, Value>>()
                .into();
            let by_type: Value = TASK_TYPES
                .iter()
                .map(|t| (t.to_string(), json!(types.get(*t).copied().unwrap_or(0))))
                .collect::<serde_json::Map<String, Value>>()
                .into();
            json!({
                "id": id,
                "teamId": r.get::<Uuid, _>("team_id"),
                "name": r.get::<String, _>("name"),
                "key": r.get::<String, _>("key"),
                "description": r.get::<String, _>("description"),
                "ownerId": r.get::<Option<Uuid>, _>("owner_id"),
                "ownerName": r.get::<Option<String>, _>("owner_name"),
                "createdBy": r.get::<Option<Uuid>, _>("created_by"),
                "total": total,
                "unassigned": r.get::<i64, _>("unassigned"),
                "pending": r.get::<i64, _>("pending"),
                "inProgress": r.get::<i64, _>("in_progress"),
                "paused": r.get::<i64, _>("paused"),
                "pendingReview": r.get::<i64, _>("pending_review"),
                "completed": completed,
                "cancelled": cancelled,
                "overdue": r.get::<i64, _>("overdue"),
                "completionRate": rate,
                "byPriority": by_priority,
                "byType": by_type,
                "memberStats": member_map.get(&id).cloned().unwrap_or_default(),
            })
        })
        .collect();

    Ok(json!({
        "personal": personal,
        "projects": projects,
        "generatedAt": Utc::now(),
    }))
}

// ---------------------------------------------------------------------------
// HTTP API handlers (`/api/tasks.*`) - thin wrappers over the shared services
// ---------------------------------------------------------------------------

macro_rules! api_fn {
    ($name:ident, $svc:ident) => {
        pub async fn $name(State(st): State<AppState>, auth: Auth, Json(body): Json<Value>) -> ApiResult<Json<Value>> {
            ok($svc(&st, &auth, body).await?)
        }
    };
}

api_fn!(api_projects_list, project_list);
api_fn!(api_projects_create, project_create);
api_fn!(api_projects_update, project_update);
api_fn!(api_dashboard, dashboard);

api_fn!(api_task_list, task_list);
api_fn!(api_task_get, task_get);
api_fn!(api_task_create, task_create);
api_fn!(api_task_update, task_update);
api_fn!(api_task_assign, task_assign);
api_fn!(api_task_decompose, task_decompose);
api_fn!(api_task_transition, task_transition);
api_fn!(api_task_update_progress, task_update_progress);
api_fn!(api_task_add_comment, task_add_comment);
api_fn!(api_task_submit_review, task_submit_review);
api_fn!(api_task_review, task_review);
api_fn!(api_task_add_dependency, task_add_dependency);
api_fn!(api_task_remove_dependency, task_remove_dependency);
api_fn!(api_task_archive, task_archive);
api_fn!(api_task_delete, task_delete);
api_fn!(api_task_history, task_history);

api_fn!(api_artifact_list, artifact_list);
api_fn!(api_artifact_add, artifact_add);
api_fn!(api_artifact_update, artifact_update);
api_fn!(api_artifact_remove, artifact_remove);

api_fn!(api_session_list, session_list);
