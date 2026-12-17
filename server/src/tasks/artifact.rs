//! Research & development artifacts attached to a task (source code, commits, docs, reports...).

use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::PgConnection;
use uuid::Uuid;

use super::*;

// ---------------------------------------------------------------------------
// shared helpers (also used by `sync.rs`)
// ---------------------------------------------------------------------------

/// Dedupe key used by `tm_task_artifacts (task_id, dedupe_key)`.
///
/// * an explicit key (`artifactKey` / `dedupeKey`) is namespaced with `key:`
/// * otherwise a stable hash of (type, name, path, commit) is used
pub(crate) fn make_dedupe_key(explicit: Option<&str>, kind: &str, name: &str, path: &str, commit_id: &str) -> String {
    match explicit.map(str::trim).filter(|s| !s.is_empty()) {
        Some(k) => format!("key:{k}"),
        None => format!("auto:{}", crate::util::sha256_hex(&format!("{kind}\u{1f}{name}\u{1f}{path}\u{1f}{commit_id}"))),
    }
}

pub(crate) struct ArtifactInput {
    pub artifact_type: String,
    pub name: String,
    pub description: String,
    pub path_or_url: String,
    pub repository: String,
    pub branch: String,
    pub commit_id: String,
    pub version: String,
    pub dedupe_key: String,
}

/// Insert or update an artifact by `(task_id, dedupe_key)`. Returns `(id, inserted)`.
pub(crate) async fn upsert_artifact_tx(
    conn: &mut PgConnection,
    task_id: Uuid,
    auth: &Auth,
    ctx: &ActorCtx,
    input: &ArtifactInput,
    synced: bool,
) -> ApiResult<(Uuid, bool)> {
    let row = sqlx::query(
        "INSERT INTO tm_task_artifacts (id, task_id, artifact_type, name, description, path_or_url, repository, branch, commit_id, version, \
            status, dedupe_key, created_by, last_synced_at, ai_session_id, tool_name) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, 'active', $11, $12, \
            CASE WHEN $13 THEN now() ELSE NULL END, $14, $15) \
         ON CONFLICT (task_id, dedupe_key) DO UPDATE SET \
            artifact_type = EXCLUDED.artifact_type, \
            name = EXCLUDED.name, \
            description = CASE WHEN EXCLUDED.description <> '' THEN EXCLUDED.description ELSE tm_task_artifacts.description END, \
            path_or_url = CASE WHEN EXCLUDED.path_or_url <> '' THEN EXCLUDED.path_or_url ELSE tm_task_artifacts.path_or_url END, \
            repository = CASE WHEN EXCLUDED.repository <> '' THEN EXCLUDED.repository ELSE tm_task_artifacts.repository END, \
            branch = CASE WHEN EXCLUDED.branch <> '' THEN EXCLUDED.branch ELSE tm_task_artifacts.branch END, \
            commit_id = CASE WHEN EXCLUDED.commit_id <> '' THEN EXCLUDED.commit_id ELSE tm_task_artifacts.commit_id END, \
            version = CASE WHEN EXCLUDED.version <> '' THEN EXCLUDED.version ELSE tm_task_artifacts.version END, \
            status = 'active', \
            updated_at = now(), \
            last_synced_at = CASE WHEN $13 THEN now() ELSE tm_task_artifacts.last_synced_at END, \
            ai_session_id = COALESCE(EXCLUDED.ai_session_id, tm_task_artifacts.ai_session_id), \
            tool_name = COALESCE(EXCLUDED.tool_name, tm_task_artifacts.tool_name) \
         RETURNING id, (xmax = 0) AS inserted",
    )
    .bind(Uuid::new_v4())
    .bind(task_id)
    .bind(&input.artifact_type)
    .bind(&input.name)
    .bind(&input.description)
    .bind(&input.path_or_url)
    .bind(&input.repository)
    .bind(&input.branch)
    .bind(&input.commit_id)
    .bind(&input.version)
    .bind(&input.dedupe_key)
    .bind(auth.user.id)
    .bind(synced)
    .bind(ctx.session_id.as_deref())
    .bind(ctx.tool_name.as_deref())
    .fetch_one(&mut *conn)
    .await?;
    let id: Uuid = row.get("id");
    let inserted: bool = row.get("inserted");
    Ok((id, inserted))
}

pub(crate) async fn fetch_artifact(conn: &mut PgConnection, id: Uuid) -> ApiResult<Value> {
    let sql = format!("{ARTIFACT_SELECT} WHERE a.id = $1");
    let row = sqlx::query(&sql).bind(id).fetch_one(&mut *conn).await?;
    Ok(artifact_json(&row))
}

async fn ensure_artifact_writer(auth: &Auth, t: &TaskRow, conn: &mut PgConnection) -> ApiResult<()> {
    ensure_writer(auth)?;
    if can_edit(auth, t) {
        return Ok(());
    }
    let me = auth.user.id;
    if is_collaborator(&mut *conn, t.id, me).await? || is_participant(&mut *conn, t.id, me).await? {
        return Ok(());
    }
    Err(forbidden("只有任务负责人、创建人、项目负责人、工作区管理员、协作人员或研发参与人员可以维护研发产物"))
}

fn short(s: &str, n: usize) -> String {
    let v: String = s.chars().take(n).collect();
    if s.chars().count() > n {
        format!("{v}…")
    } else {
        v
    }
}

fn find_row_opt<'a>(val: &'a Option<String>) -> Option<&'a str> {
    val.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

// ---------------------------------------------------------------------------
// artifact_list
// ---------------------------------------------------------------------------

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ListArtifactsReq {
    id: Option<String>,
    #[serde(rename = "type")]
    artifact_type: Option<String>,
    include_removed: Option<bool>,
}

pub async fn artifact_list(st: &AppState, auth: &Auth, args: Value) -> ApiResult<Value> {
    let team = auth.team()?;
    let req: ListArtifactsReq = parse_req(args)?;
    let task_ref = req.id.as_deref().ok_or_else(|| validation("缺少任务编号 id"))?;
    let t = load_task(&st.db, team, task_ref, false).await?;
    let mut items = list_artifacts(&st.db, t.id, req.include_removed.unwrap_or(false)).await?;
    if let Some(kind) = find_row_opt(&req.artifact_type) {
        check_choice(kind, ARTIFACT_TYPES, "type")?;
        items.retain(|a| a["type"].as_str() == Some(kind));
    }
    Ok(json!({ "taskId": t.id, "taskNo": t.task_no, "items": items }))
}

// ---------------------------------------------------------------------------
// artifact_add
// ---------------------------------------------------------------------------

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct AddArtifactReq {
    id: Option<String>,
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
    session_id: Option<String>,
    tool_name: Option<String>,
}

pub async fn artifact_add(st: &AppState, auth: &Auth, args: Value) -> ApiResult<Value> {
    ensure_writer(auth)?;
    let team = auth.team()?;
    let req: AddArtifactReq = parse_req(args)?;
    let task_ref = req.id.as_deref().ok_or_else(|| validation("缺少任务编号 id"))?;
    let kind = find_row_opt(&req.artifact_type).ok_or_else(|| validation("缺少产物类型 type"))?.to_string();
    check_choice(&kind, ARTIFACT_TYPES, "type")?;
    let name = trimmed(&req.name).ok_or_else(|| validation("缺少产物名称 name"))?;
    let path = req.path_or_url.as_deref().unwrap_or("").trim().to_string();
    let repository = req.repository.as_deref().unwrap_or("").trim().to_string();
    let branch = req.branch.as_deref().unwrap_or("").trim().to_string();
    let commit_id = req.commit_id.as_deref().unwrap_or("").trim().to_string();
    let version = req.version.as_deref().unwrap_or("").trim().to_string();
    let description = req.description.as_deref().unwrap_or("").trim().to_string();
    let explicit = find_row_opt(&req.artifact_key).or_else(|| find_row_opt(&req.dedupe_key));
    let dedupe_key = make_dedupe_key(explicit, &kind, &name, &path, &commit_id);
    let ctx = ActorCtx::with_session(auth, req.session_id.as_deref(), req.tool_name.as_deref());

    let mut tx = st.db.begin().await?;
    let t = load_task(&mut *tx, team, task_ref, true).await?;
    ensure_not_archived(&t)?;
    ensure_artifact_writer(auth, &t, &mut tx).await?;

    let input = ArtifactInput {
        artifact_type: kind.clone(),
        name: name.clone(),
        description,
        path_or_url: path.clone(),
        repository,
        branch,
        commit_id: commit_id.clone(),
        version,
        dedupe_key,
    };
    let (aid, inserted) = upsert_artifact_tx(&mut *tx, t.id, auth, &ctx, &input, false).await?;
    let art = fetch_artifact(&mut *tx, aid).await?;
    add_activity(
        &mut *tx,
        Activity {
            task_id: t.id,
            actor: auth,
            ctx: &ctx,
            action: if inserted { "artifact_added" } else { "artifact_updated" },
            summary: format!(
                "{}研发产物：{}（{}）",
                if inserted { "新增" } else { "更新" },
                short(&name, 60),
                artifact_type_label(&kind)
            ),
            field: Some("artifacts"),
            old_value: None,
            new_value: None,
            content: None,
            metadata: json!({
                "artifactId": aid,
                "type": kind,
                "name": name,
                "pathOrUrl": path,
                "commitId": commit_id,
                "inserted": inserted,
            }),
        },
    )
    .await?;
    sqlx::query("UPDATE tm_tasks SET updated_at = now() WHERE id = $1").bind(t.id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(json!({ "taskId": t.id, "taskNo": t.task_no, "artifact": art, "created": inserted }))
}

// ---------------------------------------------------------------------------
// artifact_update
// ---------------------------------------------------------------------------

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct UpdateArtifactReq {
    id: Option<String>,
    artifact_id: Option<String>,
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
    session_id: Option<String>,
    tool_name: Option<String>,
}

pub async fn artifact_update(st: &AppState, auth: &Auth, args: Value) -> ApiResult<Value> {
    ensure_writer(auth)?;
    let team = auth.team()?;
    let req: UpdateArtifactReq = parse_req(args)?;
    let task_ref = req.id.as_deref().ok_or_else(|| validation("缺少任务编号 id"))?;
    let art_ref = find_row_opt(&req.artifact_id).ok_or_else(|| validation("缺少产物编号 artifactId"))?;
    let aid: Uuid = art_ref.parse().map_err(|_| validation("artifactId 应为 UUID"))?;
    let ctx = ActorCtx::with_session(auth, req.session_id.as_deref(), req.tool_name.as_deref());

    let mut tx = st.db.begin().await?;
    let t = load_task(&mut *tx, team, task_ref, true).await?;
    ensure_not_archived(&t)?;
    ensure_artifact_writer(auth, &t, &mut tx).await?;

    let old = sqlx::query("SELECT * FROM tm_task_artifacts WHERE id = $1 AND task_id = $2 AND status <> 'removed'")
        .bind(aid)
        .bind(t.id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| not_found("研发产物不存在或已移除"))?;
    let old_type: String = old.get("artifact_type");
    let old_name: String = old.get("name");
    let old_desc: String = old.get("description");
    let old_path: String = old.get("path_or_url");
    let old_repo: String = old.get("repository");
    let old_branch: String = old.get("branch");
    let old_commit: String = old.get("commit_id");
    let old_version: String = old.get("version");
    let old_status: String = old.get("status");

    let mut changed: Vec<&str> = Vec::new();

    let mut new_type = old_type.clone();
    if let Some(v) = find_row_opt(&req.artifact_type) {
        check_choice(v, ARTIFACT_TYPES, "type")?;
        if v != old_type {
            new_type = v.to_string();
            changed.push("type");
        }
    }
    let new_name = match req.name.as_deref().map(str::trim) {
        Some("") => return Err(validation("产物名称 name 不能为空")),
        Some(s) => {
            if s != old_name {
                changed.push("name");
            }
            s.to_string()
        }
        None => old_name.clone(),
    };
    let new_desc = match &req.description {
        Some(s) => {
            let v = s.trim().to_string();
            if v != old_desc {
                changed.push("description");
            }
            v
        }
        None => old_desc.clone(),
    };
    let new_path = match &req.path_or_url {
        Some(s) => {
            let v = s.trim().to_string();
            if v != old_path {
                changed.push("pathOrUrl");
            }
            v
        }
        None => old_path.clone(),
    };
    let new_repo = match &req.repository {
        Some(s) => {
            let v = s.trim().to_string();
            if v != old_repo {
                changed.push("repository");
            }
            v
        }
        None => old_repo.clone(),
    };
    let new_branch = match &req.branch {
        Some(s) => {
            let v = s.trim().to_string();
            if v != old_branch {
                changed.push("branch");
            }
            v
        }
        None => old_branch.clone(),
    };
    let new_commit = match &req.commit_id {
        Some(s) => {
            let v = s.trim().to_string();
            if v != old_commit {
                changed.push("commitId");
            }
            v
        }
        None => old_commit.clone(),
    };
    let new_version = match &req.version {
        Some(s) => {
            let v = s.trim().to_string();
            if v != old_version {
                changed.push("version");
            }
            v
        }
        None => old_version.clone(),
    };
    let new_status = match find_row_opt(&req.status) {
        Some(v) => {
            check_choice(v, ARTIFACT_STATUSES, "status")?;
            if v != old_status {
                changed.push("status");
            }
            v.to_string()
        }
        None => old_status.clone(),
    };

    if changed.is_empty() {
        let art = fetch_artifact(&mut *tx, aid).await?;
        tx.commit().await?;
        return Ok(json!({ "taskId": t.id, "taskNo": t.task_no, "artifact": art, "changed": changed }));
    }

    sqlx::query(
        "UPDATE tm_task_artifacts SET artifact_type = $2, name = $3, description = $4, path_or_url = $5, repository = $6, \
            branch = $7, commit_id = $8, version = $9, status = $10, updated_at = now() WHERE id = $1",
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
    .execute(&mut *tx)
    .await?;

    add_activity(
        &mut *tx,
        Activity {
            task_id: t.id,
            actor: auth,
            ctx: &ctx,
            action: "artifact_updated",
            summary: format!("更新研发产物：{}（{}）", short(&new_name, 60), changed.join("、")),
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
            }),
        },
    )
    .await?;
    sqlx::query("UPDATE tm_tasks SET updated_at = now() WHERE id = $1").bind(t.id).execute(&mut *tx).await?;
    let art = fetch_artifact(&mut *tx, aid).await?;
    tx.commit().await?;
    Ok(json!({ "taskId": t.id, "taskNo": t.task_no, "artifact": art, "changed": changed }))
}

// ---------------------------------------------------------------------------
// artifact_remove (soft removal: status = 'removed')
// ---------------------------------------------------------------------------

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct RemoveArtifactReq {
    id: Option<String>,
    artifact_id: Option<String>,
    session_id: Option<String>,
    tool_name: Option<String>,
}

pub async fn artifact_remove(st: &AppState, auth: &Auth, args: Value) -> ApiResult<Value> {
    ensure_writer(auth)?;
    let team = auth.team()?;
    let req: RemoveArtifactReq = parse_req(args)?;
    let task_ref = req.id.as_deref().ok_or_else(|| validation("缺少任务编号 id"))?;
    let art_ref = find_row_opt(&req.artifact_id).ok_or_else(|| validation("缺少产物编号 artifactId"))?;
    let aid: Uuid = art_ref.parse().map_err(|_| validation("artifactId 应为 UUID"))?;
    let ctx = ActorCtx::with_session(auth, req.session_id.as_deref(), req.tool_name.as_deref());

    let mut tx = st.db.begin().await?;
    let t = load_task(&mut *tx, team, task_ref, true).await?;
    ensure_not_archived(&t)?;
    ensure_artifact_writer(auth, &t, &mut tx).await?;

    let row = sqlx::query("SELECT name, artifact_type, status FROM tm_task_artifacts WHERE id = $1 AND task_id = $2")
        .bind(aid)
        .bind(t.id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| not_found("研发产物不存在"))?;
    let old_status: String = row.get("status");
    let name: String = row.get("name");
    let kind: String = row.get("artifact_type");
    if old_status == "removed" {
        tx.commit().await?;
        return Ok(json!({ "taskId": t.id, "taskNo": t.task_no, "artifactId": aid, "status": "removed", "removed": true }));
    }
    sqlx::query("UPDATE tm_task_artifacts SET status = 'removed', updated_at = now() WHERE id = $1")
        .bind(aid)
        .execute(&mut *tx)
        .await?;
    add_activity(
        &mut *tx,
        Activity {
            task_id: t.id,
            actor: auth,
            ctx: &ctx,
            action: "artifact_removed",
            summary: format!("移除研发产物：{}（{}）", short(&name, 60), artifact_type_label(&kind)),
            field: Some("artifacts"),
            old_value: Some(json!("active")),
            new_value: Some(json!("removed")),
            content: None,
            metadata: json!({ "artifactId": aid, "type": kind, "name": name }),
        },
    )
    .await?;
    sqlx::query("UPDATE tm_tasks SET updated_at = now() WHERE id = $1").bind(t.id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(json!({ "taskId": t.id, "taskNo": t.task_no, "artifactId": aid, "status": "removed", "removed": true }))
}
