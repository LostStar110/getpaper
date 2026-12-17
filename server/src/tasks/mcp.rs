//! MCP tools of the R&D task management module.
//!
//! Exposed through the existing `/mcp` Streamable HTTP endpoint (`api::mcp`). Tool calls go
//! through the very same service functions as the REST API (`/api/tasks.*`).
//!
//! Unified tool result (JSON text inside `content[0].text`):
//! `{ "ok": true,  "data": {...}, "errorCode": null, "errorMessage": null }`
//! `{ "ok": false, "data": null,  "errorCode": "validation_error", "errorMessage": "..." }`

use serde_json::{json, Value};

use super::*;
use crate::auth::Auth;

fn envelope_ok(data: Value) -> Value {
    json!({ "ok": true, "data": data, "errorCode": null, "errorMessage": null })
}

fn envelope_err(code: &str, message: &str) -> Value {
    json!({ "ok": false, "data": null, "errorCode": code, "errorMessage": message })
}

fn is_read_only(name: &str) -> bool {
    matches!(
        name,
        "task_project_list" | "task_get" | "task_list" | "task_get_history" | "task_artifact_list" | "task_dashboard"
    )
}

// ---------------------------------------------------------------------------
// tool definitions
// ---------------------------------------------------------------------------

fn t(name: &str, title: &str, desc: &str, props: Value, required: &[&str], read_only: bool) -> Value {
    json!({
        "name": name,
        "title": title,
        "description": desc,
        "inputSchema": { "type": "object", "properties": props, "required": required },
        "annotations": { "readOnlyHint": read_only, "destructiveHint": name == "task_delete" },
    })
}

pub fn tool_definitions() -> Vec<Value> {
    let task_id = || json!({ "type": "string", "description": "任务 ID、任务编号（如 TASK-0001）或外部编号" });
    let user_ref = || json!({ "type": "string", "description": "用户 ID、邮箱、姓名，或 me 表示当前用户" });
    let str_arr = |desc: &str| json!({ "type": "array", "items": { "type": "string" }, "description": desc });
    let date = |desc: &str| json!({ "type": "string", "description": desc });

    let mut tools = vec![
        // ---------------- projects / dashboard ----------------
        t(
            "task_project_list",
            "研发项目列表",
            "列出当前工作区的研发项目，包含项目统计（任务总数、未完成数等）。",
            json!({ "includeArchived": { "type": "boolean", "description": "是否包含已归档项目，默认 false" } }),
            &[],
            true,
        ),
        t(
            "task_project_create",
            "创建研发项目",
            "创建研发项目（任务编号前缀默认取名称的大写字母/数字）。",
            json!({
                "name": { "type": "string", "description": "项目名称（必填，工作区内唯一）" },
                "key": { "type": "string", "description": "任务编号前缀（2-10 位字母/数字，可选；不传则自动生成）" },
                "description": { "type": "string" },
                "ownerId": user_ref(),
            }),
            &["name"],
            false,
        ),
        t(
            "task_project_update",
            "更新研发项目",
            "修改研发项目名称、描述、负责人或归档状态（需为工作区管理员、项目负责人或项目创建人）。",
            json!({
                "id": { "type": "string", "description": "项目 ID、key 或名称（必填）" },
                "name": { "type": "string" },
                "description": { "type": "string" },
                "ownerId": user_ref(),
                "archived": { "type": "boolean", "description": "true 归档，false 取消归档" },
            }),
            &["id"],
            false,
        ),
        t(
            "task_dashboard",
            "研发工作台",
            "个人研发工作台：返回当前用户待办统计（创建、负责、参与、待验收、即将到期、已逾期、进行中、已完成的数量与任务清单）和各项目汇总（状态分布、优先级/类型分布、成员统计、完成率、逾期数）。",
            json!({}),
            &[],
            true,
        ),
        // ---------------- task CRUD / query ----------------
        t(
            "task_create",
            "创建研发任务",
            "创建研发任务。title 必填；用 project（项目 ID/key/名称）或 projectId 指定项目，或通过 parentId 指定父任务（继承父任务项目）。有 assigneeId 时初始状态为 pending，否则为 unassigned。负责人与验收人不能是同一人。任务编号自动生成（项目前缀-4 位序号）。",
            json!({
                "title": { "type": "string", "description": "任务标题（必填）" },
                "project": { "type": "string", "description": "所属项目 ID、key 或名称" },
                "projectId": { "type": "string", "description": "所属项目 ID（与 project 二选一）" },
                "type": { "type": "string", "enum": TASK_TYPES, "description": "任务类型，默认 feature" },
                "description": { "type": "string", "description": "任务描述" },
                "businessRules": { "type": "string", "description": "业务规则" },
                "acceptanceCriteria": { "type": "string", "description": "验收标准" },
                "deliveryRequirements": { "type": "string", "description": "交付要求" },
                "priority": { "type": "string", "enum": PRIORITIES, "description": "优先级，默认 medium" },
                "assigneeId": user_ref(),
                "collaboratorIds": str_arr("协作人列表"),
                "reviewerId": user_ref(),
                "parentId": task_id(),
                "plannedStartAt": date("计划开始日期 YYYY-MM-DD"),
                "plannedEndAt": date("计划完成日期 YYYY-MM-DD"),
                "dependsOn": str_arr("前置依赖任务列表（任务 ID/任务编号/外部编号）"),
                "externalNo": { "type": "string", "description": "外部系统编号（工作区内唯一，可选）" },
                "sessionId": { "type": "string", "description": "AI 会话标识（可选）" },
                "toolName": { "type": "string", "description": "调用工具/Agent 名称（可选）" },
            }),
            &["title"],
            false,
        ),
        t(
            "task_update",
            "更新研发任务",
            "修改研发任务的结构化字段：标题、类型、描述、业务规则、验收标准、交付要求、优先级、计划起止日期、验收人、外部编号、父任务。只传需要变更的字段；不能直接修改 status/progress/assigneeId/collaboratorIds（请使用 task_transition、task_update_progress、task_assign）。",
            json!({
                "id": task_id(),
                "title": { "type": "string" },
                "type": { "type": "string", "enum": TASK_TYPES },
                "description": { "type": "string" },
                "businessRules": { "type": "string" },
                "acceptanceCriteria": { "type": "string" },
                "deliveryRequirements": { "type": "string" },
                "priority": { "type": "string", "enum": PRIORITIES },
                "plannedStartAt": date("YYYY-MM-DD，空字符串表示清空"),
                "plannedEndAt": date("YYYY-MM-DD，空字符串表示清空"),
                "reviewerId": user_ref(),
                "externalNo": { "type": "string", "description": "外部系统编号，空字符串表示清空" },
                "parentId": task_id(),
                "sessionId": { "type": "string" },
                "toolName": { "type": "string" },
            }),
            &["id"],
            false,
        ),
        t(
            "task_get",
            "获取任务详情",
            "获取研发任务完整详情：基本信息、业务规则、验收标准、交付要求、项目、协作人、参与人、依赖/被依赖任务、子任务、进度记录、交付验收记录、研发产物、AI 会话、操作时间线，以及当前调用者的 permissions。",
            json!({ "id": task_id() }),
            &["id"],
            true,
        ),
        t(
            "task_list",
            "查询研发任务列表",
            "查询研发任务列表，支持按项目、状态、优先级、类型、负责人、创建人、验收人、协作人、参与人、父任务、关键字、计划完成日期范围过滤，支持排序和分页。",
            json!({
                "project": { "type": "string", "description": "项目 ID、key 或名称" },
                "status": { "type": "string", "enum": STATUSES },
                "priority": { "type": "string", "enum": PRIORITIES },
                "type": { "type": "string", "enum": TASK_TYPES },
                "assigneeId": user_ref(),
                "creatorId": user_ref(),
                "reviewerId": user_ref(),
                "collaboratorId": user_ref(),
                "participantId": user_ref(),
                "parentId": task_id(),
                "topLevel": { "type": "boolean", "description": "true 只看顶层任务（无父任务）" },
                "search": { "type": "string", "description": "关键字（匹配编号、标题、外部编号、描述、业务规则、验收标准）" },
                "dueFrom": date("计划完成日期下限 YYYY-MM-DD"),
                "dueTo": date("计划完成日期上限 YYYY-MM-DD"),
                "includeArchived": { "type": "boolean", "description": "是否包含已归档任务，默认 false" },
                "sort": { "type": "string", "enum": ["createdAt", "updatedAt", "plannedEndAt", "plannedStartAt", "taskNo", "title", "priority", "status"], "description": "排序字段，默认 updatedAt" },
                "direction": { "type": "string", "enum": ["asc", "desc"], "description": "排序方向，默认 desc" },
                "page": { "type": "integer", "description": "页码，默认 1" },
                "pageSize": { "type": "integer", "description": "每页条数（1-200），默认 20" },
            }),
            &[],
            true,
        ),
        // ---------------- assignment / decomposition / lifecycle ----------------
        t(
            "task_assign",
            "分配任务",
            "分配/变更任务负责人、验收人、协作人、优先级和计划日期。assigneeId 传空字符串表示取消分配（仅 unassigned/pending 的任务可取消）；已完成、已取消、待验收的任务不能变更负责人；负责人与验收人不能是同一人。传 collaboratorIds 时会以给定列表整体替换协作人（空数组表示清空）。",
            json!({
                "id": task_id(),
                "assigneeId": { "type": "string", "description": "负责人（用户 ID/邮箱/姓名/me；空字符串表示取消分配）" },
                "reviewerId": { "type": "string", "description": "验收人（用户 ID/邮箱/姓名/me；空字符串表示清空）" },
                "collaboratorIds": str_arr("协作人列表（整体替换）"),
                "priority": { "type": "string", "enum": PRIORITIES },
                "plannedStartAt": date("YYYY-MM-DD，空字符串表示清空"),
                "plannedEndAt": date("YYYY-MM-DD，空字符串表示清空"),
                "reason": { "type": "string", "description": "分配/变更原因（可选）" },
                "sessionId": { "type": "string" },
                "toolName": { "type": "string" },
            }),
            &["id"],
            false,
        ),
        t(
            "task_decompose",
            "拆解任务",
            "将任务拆解为多个子任务并建立父子关系；每个子任务可指定标题（必填）、类型、描述、业务规则、验收标准、交付要求、优先级、负责人、协作人、验收人、计划起止日期、前置依赖和外部编号。",
            json!({
                "id": task_id(),
                "subtasks": {
                    "type": "array",
                    "description": "子任务列表（1-50 项）",
                    "items": {
                        "type": "object",
                        "properties": {
                            "title": { "type": "string" },
                            "type": { "type": "string", "enum": TASK_TYPES },
                            "description": { "type": "string" },
                            "businessRules": { "type": "string" },
                            "acceptanceCriteria": { "type": "string" },
                            "deliveryRequirements": { "type": "string" },
                            "priority": { "type": "string", "enum": PRIORITIES },
                            "assigneeId": user_ref(),
                            "collaboratorIds": str_arr("协作人列表"),
                            "reviewerId": user_ref(),
                            "plannedStartAt": date("YYYY-MM-DD"),
                            "plannedEndAt": date("YYYY-MM-DD"),
                            "dependsOn": str_arr("前置依赖（已存在的任务 ID/编号/外部编号）"),
                            "externalNo": { "type": "string" },
                        },
                        "required": ["title"],
                    },
                },
                "sessionId": { "type": "string" },
                "toolName": { "type": "string" },
            }),
            &["id", "subtasks"],
            false,
        ),
        t(
            "task_transition",
            "任务状态流转",
            "执行任务生命周期流转：start（pending→in_progress，需已分配负责人且所有前置依赖已完成）、pause（in_progress→paused，需 reason）、resume（paused→in_progress，需所有前置依赖已完成）、cancel（unassigned/pending/in_progress/paused→cancelled，需 reason）。任务完成必须走 task_submit_review + task_review（人工验收通过）。",
            json!({
                "id": task_id(),
                "action": { "type": "string", "enum": ["start", "pause", "resume", "cancel"], "description": "流转动作" },
                "reason": { "type": "string", "description": "原因（pause/cancel 必填）" },
                "sessionId": { "type": "string" },
                "toolName": { "type": "string" },
            }),
            &["id", "action"],
            false,
        ),
        t(
            "task_update_progress",
            "更新任务进度",
            "更新任务完成比例（0-100）并记录本次完成内容 completedWork（必填）、剩余工作、问题、风险、预计完成日期。仅进行中的任务可更新；仅负责人、创建人、项目负责人、工作区管理员、协作人或研发参与人可操作。",
            json!({
                "id": task_id(),
                "progress": { "type": "integer", "minimum": 0, "maximum": 100, "description": "完成比例 0-100" },
                "completedWork": { "type": "string", "description": "本次完成内容（必填）" },
                "remainingWork": { "type": "string", "description": "剩余工作" },
                "issues": { "type": "string", "description": "当前问题" },
                "risks": { "type": "string", "description": "风险" },
                "estimatedCompletionAt": date("预计完成日期 YYYY-MM-DD"),
                "sessionId": { "type": "string" },
                "toolName": { "type": "string" },
            }),
            &["id", "progress", "completedWork"],
            false,
        ),
        t(
            "task_add_comment",
            "添加任务评论",
            "为任务添加评论（写入操作时间线，记录评论人、AI 会话与工具信息）。",
            json!({
                "id": task_id(),
                "content": { "type": "string", "description": "评论内容" },
                "sessionId": { "type": "string" },
                "toolName": { "type": "string" },
            }),
            &["id", "content"],
            false,
        ),
        // ---------------- acceptance ----------------
        t(
            "task_submit_review",
            "提交验收",
            "将进行中的任务提交验收：deliveryNote 必填（交付说明），可附带 deliverables（交付物列表）与 artifactIds（任务已有产物 ID 列表，会自动合并进交付物）；任务状态变为 pending_review，等待验收人验收。",
            json!({
                "id": task_id(),
                "deliveryNote": { "type": "string", "description": "交付说明（必填）" },
                "deliverables": {
                    "type": "array",
                    "description": "交付物列表，元素可以是字符串或对象（如 {name, pathOrUrl, type, description}）",
                    "items": {},
                },
                "artifactIds": str_arr("已有研发产物 artifactId 列表"),
                "sessionId": { "type": "string" },
                "toolName": { "type": "string" },
            }),
            &["id", "deliveryNote"],
            false,
        ),
        t(
            "task_review",
            "验收任务",
            "验收待验收状态的任务：conclusion=approved 通过（任务变为 completed，进度置为 100%，记录实际完成时间）；conclusion=rejected 退回（任务回到 in_progress，comment 必填）。负责人不能被指定为验收人，验收人不能验收自己负责的任务；未指定验收人时由工作区管理员或项目负责人验收。",
            json!({
                "id": task_id(),
                "reviewId": { "type": "string", "description": "验收记录 ID（可选，默认当前待验收记录）" },
                "conclusion": { "type": "string", "enum": ["approved", "rejected"], "description": "验收结论" },
                "comment": { "type": "string", "description": "验收意见（退回时必填）" },
                "criteriaResults": { "type": "object", "description": "验收标准逐项核对结果（JSON 对象）" },
                "sessionId": { "type": "string" },
                "toolName": { "type": "string" },
            }),
            &["id", "conclusion"],
            false,
        ),
        // ---------------- history / dependencies / archive / delete ----------------
        t(
            "task_get_history",
            "任务操作历史",
            "查询任务的操作历史/操作时间线（人工操作、AI 操作、系统事件、评论、进度更新、验收记录等），可按 action 过滤并分页。",
            json!({
                "id": task_id(),
                "action": { "type": "string", "description": "按动作类型过滤，如 created、updated、assigned、status_changed、progress_updated、comment、review_submitted、review_approved、review_rejected、artifact_added、sync 等" },
                "page": { "type": "integer", "description": "页码，默认 1" },
                "pageSize": { "type": "integer", "description": "每页条数（1-200），默认 20" },
            }),
            &["id"],
            true,
        ),
        t(
            "task_add_dependency",
            "添加任务依赖",
            "为任务添加前置依赖（dependsOn 必须先完成，当前任务才能开始/恢复）。不允许自依赖、循环依赖，也不能依赖已取消或已归档的任务。",
            json!({ "id": task_id(), "dependsOn": task_id() }),
            &["id", "dependsOn"],
            false,
        ),
        t(
            "task_remove_dependency",
            "移除任务依赖",
            "移除任务的前置依赖。",
            json!({ "id": task_id(), "dependsOn": task_id() }),
            &["id", "dependsOn"],
            false,
        ),
        t(
            "task_archive",
            "归档/取消归档任务",
            "归档或取消归档任务。已归档任务不可编辑、流转、更新进度或同步研发进展。",
            json!({
                "id": task_id(),
                "archived": { "type": "boolean", "description": "默认 true（归档）；false 表示取消归档" },
            }),
            &["id"],
            false,
        ),
        t(
            "task_delete",
            "删除任务",
            "软删除任务（仅工作区管理员或任务创建人；存在子任务时不可删除）。",
            json!({ "id": task_id() }),
            &["id"],
            false,
        ),
        // ---------------- artifacts ----------------
        t(
            "task_artifact_list",
            "查询研发产物",
            "查询任务的研发产物列表，可按类型过滤，includeRemoved=true 时包含已移除产物。",
            json!({
                "id": task_id(),
                "type": { "type": "string", "enum": ARTIFACT_TYPES },
                "includeRemoved": { "type": "boolean", "description": "是否包含已移除产物，默认 false" },
            }),
            &["id"],
            true,
        ),
        t(
            "task_artifact_add",
            "新增研发产物",
            "为任务新增或更新研发产物。相同任务内 artifactKey（或 type+name+pathOrUrl+commitId 相同）的产物会被合并更新而不重复创建。",
            json!({
                "id": task_id(),
                "type": { "type": "string", "enum": ARTIFACT_TYPES, "description": "产物类型" },
                "name": { "type": "string", "description": "产物名称" },
                "description": { "type": "string", "description": "产物说明" },
                "pathOrUrl": { "type": "string", "description": "文件路径或访问链接" },
                "repository": { "type": "string", "description": "代码仓库" },
                "branch": { "type": "string", "description": "分支" },
                "commitId": { "type": "string", "description": "提交 ID" },
                "version": { "type": "string", "description": "版本" },
                "artifactKey": { "type": "string", "description": "去重标识（相同 key 视为同一产物，重复添加会更新）" },
                "sessionId": { "type": "string" },
                "toolName": { "type": "string" },
            }),
            &["id", "type", "name"],
            false,
        ),
        t(
            "task_artifact_update",
            "更新研发产物",
            "按 artifactId 修改研发产物的名称、描述、路径/链接、仓库、分支、提交、版本、状态或类型。",
            json!({
                "id": task_id(),
                "artifactId": { "type": "string", "description": "产物 ID（UUID）" },
                "type": { "type": "string", "enum": ARTIFACT_TYPES },
                "name": { "type": "string" },
                "description": { "type": "string" },
                "pathOrUrl": { "type": "string" },
                "repository": { "type": "string" },
                "branch": { "type": "string" },
                "commitId": { "type": "string" },
                "version": { "type": "string" },
                "status": { "type": "string", "enum": ARTIFACT_STATUSES },
                "sessionId": { "type": "string" },
                "toolName": { "type": "string" },
            }),
            &["id", "artifactId"],
            false,
        ),
        t(
            "task_artifact_remove",
            "移除研发产物",
            "移除研发产物（软移除：状态置为 removed，保留历史记录）。",
            json!({
                "id": task_id(),
                "artifactId": { "type": "string", "description": "产物 ID（UUID）" },
                "sessionId": { "type": "string" },
                "toolName": { "type": "string" },
            }),
            &["id", "artifactId"],
            false,
        ),
        // ---------------- AI development sync ----------------
        t(
            "task_sync_development",
            "AI 研发过程同步",
            "AI 编码 Agent 在研发过程中同步进展（推荐每个工作节点调用一次）：一次调用可同时记录 AI 会话（sessionId/toolName）、工作说明 workNote、进度更新（progress+completedWork，仅进行中任务可用）、代码提交 commits、测试结果 testResult、新增/更新研发产物 artifacts/artifactUpdates，以及待办 pendingItems。规则：任务未分配负责人时自动以当前调用人认领（不会覆盖已有负责人）；调用人不是负责人时自动加入任务参与人；只更新请求中出现的字段（部分更新），整体在单个事务中执行；不能将任务置为已完成或已取消（完成必须经人工提交验收并通过）。同一 idempotency_key 且参数相同时重复调用返回首次结果，不会重复写入。",
            json!({
                "id": task_id(),
                "sessionId": { "type": "string", "description": "AI 会话 ID（建议每个会话固定一个值，用于会话记录与参与人关联）" },
                "toolName": { "type": "string", "description": "调用的工具/Agent 名称，如 Claude Code、Cursor、Codex" },
                "tool": { "type": "string", "description": "toolName 的别名" },
                "workNote": { "type": "string", "description": "本次工作内容说明" },
                "progress": { "type": "integer", "minimum": 0, "maximum": 100, "description": "完成比例 0-100（仅 in_progress 任务可更新）" },
                "completedWork": { "type": "string", "description": "本次完成内容（progress 存在时必填，未传时使用 workNote）" },
                "remainingWork": { "type": "string", "description": "剩余工作" },
                "issues": { "type": "string", "description": "当前问题" },
                "risks": { "type": "string", "description": "风险" },
                "estimatedCompletionAt": date("预计完成日期 YYYY-MM-DD"),
                "commits": {
                    "type": "array",
                    "description": "本次产生的代码提交（自动登记为 code_commit 产物，按 commitId 去重）",
                    "items": {
                        "type": "object",
                        "properties": {
                            "commitId": { "type": "string", "description": "提交哈希（也可用 hash 字段）" },
                            "message": { "type": "string" },
                            "repository": { "type": "string" },
                            "branch": { "type": "string" },
                            "files": str_arr("变更文件列表"),
                            "url": { "type": "string", "description": "提交链接" },
                            "name": { "type": "string", "description": "产物名称（默认由提交信息生成）" },
                            "artifactKey": { "type": "string", "description": "去重标识（可选）" },
                        },
                        "required": ["commitId"],
                    },
                },
                "testResult": {
                    "type": "object",
                    "description": "测试结果（自动登记为 test_report 产物）",
                    "properties": {
                        "passed": { "type": "boolean" },
                        "name": { "type": "string" },
                        "command": { "type": "string", "description": "执行的测试命令" },
                        "reportPath": { "type": "string", "description": "测试报告文件路径或链接" },
                        "summary": { "type": "string", "description": "测试结论摘要" },
                        "passedCount": { "type": "integer" },
                        "failedCount": { "type": "integer" },
                        "skippedCount": { "type": "integer" },
                        "artifactKey": { "type": "string" },
                    },
                },
                "artifacts": {
                    "type": "array",
                    "description": "本次新增/更新的研发产物（按 artifactKey 或内容去重）",
                    "items": {
                        "type": "object",
                        "properties": {
                            "type": { "type": "string", "enum": ARTIFACT_TYPES },
                            "name": { "type": "string" },
                            "description": { "type": "string" },
                            "pathOrUrl": { "type": "string" },
                            "repository": { "type": "string" },
                            "branch": { "type": "string" },
                            "commitId": { "type": "string" },
                            "version": { "type": "string" },
                            "artifactKey": { "type": "string" },
                            "status": { "type": "string", "enum": ARTIFACT_STATUSES },
                        },
                        "required": ["type", "name"],
                    },
                },
                "artifactUpdates": {
                    "type": "array",
                    "description": "对已有研发产物的部分更新（按 artifactId 或 artifactKey 定位，只修改出现的字段）",
                    "items": {
                        "type": "object",
                        "properties": {
                            "artifactId": { "type": "string" },
                            "artifactKey": { "type": "string" },
                            "type": { "type": "string", "enum": ARTIFACT_TYPES },
                            "name": { "type": "string" },
                            "description": { "type": "string" },
                            "pathOrUrl": { "type": "string" },
                            "repository": { "type": "string" },
                            "branch": { "type": "string" },
                            "commitId": { "type": "string" },
                            "version": { "type": "string" },
                            "status": { "type": "string", "enum": ARTIFACT_STATUSES },
                        },
                    },
                },
                "pendingItems": { "type": "string", "description": "待办/下一步事项" },
                "repository": { "type": "string", "description": "当前代码仓库（默认值，用于提交/产物/会话）" },
                "branch": { "type": "string", "description": "当前分支（默认值，用于提交/产物/会话）" },
                "claim": { "type": "boolean", "description": "是否允许自动认领未分配的任务，默认 true；false 表示只以参与人身份同步" },
                "sessionStatus": { "type": "string", "enum": ["active", "idle", "closed"], "description": "AI 会话状态（可选）" },
            }),
            &["id"],
            false,
        ),
    ];

    // every write tool accepts an optional idempotency key and optional AI session metadata
    for tool in tools.iter_mut() {
        let ro = tool["annotations"]["readOnlyHint"].as_bool().unwrap_or(false);
        if ro {
            continue;
        }
        let props = &mut tool["inputSchema"]["properties"];
        props["idempotency_key"] = json!({
            "type": "string",
            "description": "幂等键（可选）：相同键 + 相同参数重复调用返回首次结果，不会重复写入；相同键不同参数返回 idempotency_conflict",
        });
        if props.get("sessionId").is_none() {
            props["sessionId"] = json!({ "type": "string", "description": "AI 会话标识（可选）" });
        }
        if props.get("toolName").is_none() {
            props["toolName"] = json!({ "type": "string", "description": "调用工具/Agent 名称（可选）" });
        }
    }
    tools
}

// ---------------------------------------------------------------------------
// dispatch
// ---------------------------------------------------------------------------

async fn dispatch_service(st: &AppState, auth: &Auth, name: &str, args: Value) -> ApiResult<Value> {
    match name {
        "task_project_list" => project_list(st, auth, args).await,
        "task_project_create" => project_create(st, auth, args).await,
        "task_project_update" => project_update(st, auth, args).await,
        "task_create" => task_create(st, auth, args).await,
        "task_update" => task_update(st, auth, args).await,
        "task_get" => task_get(st, auth, args).await,
        "task_list" => task_list(st, auth, args).await,
        "task_assign" => task_assign(st, auth, args).await,
        "task_decompose" => task_decompose(st, auth, args).await,
        "task_transition" => task_transition(st, auth, args).await,
        "task_update_progress" => task_update_progress(st, auth, args).await,
        "task_add_comment" => task_add_comment(st, auth, args).await,
        "task_submit_review" => task_submit_review(st, auth, args).await,
        "task_review" => task_review(st, auth, args).await,
        "task_get_history" => task_history(st, auth, args).await,
        "task_add_dependency" => task_add_dependency(st, auth, args).await,
        "task_remove_dependency" => task_remove_dependency(st, auth, args).await,
        "task_archive" => task_archive(st, auth, args).await,
        "task_delete" => task_delete(st, auth, args).await,
        "task_artifact_list" => artifact_list(st, auth, args).await,
        "task_artifact_add" => artifact_add(st, auth, args).await,
        "task_artifact_update" => artifact_update(st, auth, args).await,
        "task_artifact_remove" => artifact_remove(st, auth, args).await,
        "task_dashboard" => dashboard(st, auth, args).await,
        "task_sync_development" => task_sync_development(st, auth, args).await,
        _ => Err(not_found(format!("未知任务工具：{name}"))),
    }
}

/// Executes a task MCP tool. Returns `Ok(json_text)` or `Err(json_text)` where the text is the
/// unified envelope; `Err` marks the MCP result as `isError: true`.
pub async fn call_tool(st: &AppState, auth: &Auth, name: &str, args: Value) -> Result<String, String> {
    let write = !is_read_only(name);
    let team = match auth.team() {
        Ok(t) => t,
        Err(e) => return Err(envelope_err(e.code, &e.message).to_string()),
    };

    // --- idempotency lookup (write tools with idempotency_key) ------------------------
    let idem_key = args
        .get("idempotency_key")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let mut request_hash = String::new();
    if write {
        if let Some(key) = &idem_key {
            let mut clean = args.clone();
            if let Some(obj) = clean.as_object_mut() {
                obj.remove("idempotency_key");
            }
            let canonical = serde_json::to_string(&clean).unwrap_or_default();
            request_hash = crate::util::sha256_hex(&canonical);
            let existing: Result<Option<(String, Value)>, sqlx::Error> = sqlx::query_as(
                "SELECT request_hash, response FROM tm_idempotency WHERE tool = $1 AND team_id = $2 AND idempotency_key = $3",
            )
            .bind(name)
            .bind(team)
            .bind(key)
            .fetch_optional(&st.db)
            .await;
            match existing {
                Ok(Some((hash, response))) => {
                    if hash == request_hash {
                        return Ok(response.to_string());
                    }
                    return Err(envelope_err(
                        "idempotency_conflict",
                        "相同的 idempotency_key 已用于不同的请求参数，请更换幂等键或使用相同参数重试",
                    )
                    .to_string());
                }
                Ok(None) => {}
                Err(e) => {
                    let ae: ApiError = e.into();
                    return Err(envelope_err(ae.code, &ae.message).to_string());
                }
            }
        }
    }

    // --- execute the shared business service ------------------------------------------
    match dispatch_service(st, auth, name, args).await {
        Ok(data) => {
            let env = envelope_ok(data);
            if let (true, Some(key)) = (write, &idem_key) {
                // concurrent duplicate: keep the first stored response
                let inserted = sqlx::query(
                    "INSERT INTO tm_idempotency (tool, team_id, idempotency_key, user_id, request_hash, response) \
                     VALUES ($1, $2, $3, $4, $5, $6) \
                     ON CONFLICT (tool, team_id, idempotency_key) DO NOTHING",
                )
                .bind(name)
                .bind(team)
                .bind(key)
                .bind(auth.user.id)
                .bind(&request_hash)
                .bind(&env)
                .execute(&st.db)
                .await;
                match inserted {
                    Ok(r) if r.rows_affected() == 0 => {
                        let existing: Option<(String, Value)> = sqlx::query_as(
                            "SELECT request_hash, response FROM tm_idempotency WHERE tool = $1 AND team_id = $2 AND idempotency_key = $3",
                        )
                        .bind(name)
                        .bind(team)
                        .bind(key)
                        .fetch_optional(&st.db)
                        .await
                        .ok()
                        .flatten();
                        if let Some((hash, response)) = existing {
                            if hash != request_hash {
                                return Err(envelope_err(
                                    "idempotency_conflict",
                                    "相同的 idempotency_key 已用于不同的请求参数，请更换幂等键或使用相同参数重试",
                                )
                                .to_string());
                            }
                            return Ok(response.to_string());
                        }
                    }
                    Ok(_) => {}
                    Err(e) => {
                        tracing::warn!(error = ?e, "failed to persist idempotency record");
                    }
                }
            }
            Ok(env.to_string())
        }
        Err(e) => Err(envelope_err(e.code, &e.message).to_string()),
    }
}
