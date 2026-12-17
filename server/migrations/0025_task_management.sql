-- Research & development task management module.
-- Independent from the wiki tables (tm_ prefix); workspaces are the existing teams table.

CREATE TABLE tm_projects (
    id UUID PRIMARY KEY,
    team_id UUID NOT NULL REFERENCES teams(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    key TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    owner_id UUID REFERENCES users(id) ON DELETE SET NULL,
    task_seq INTEGER NOT NULL DEFAULT 0,
    created_by UUID REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    archived_at TIMESTAMPTZ
);
CREATE UNIQUE INDEX tm_projects_team_key_idx ON tm_projects (team_id, upper(key));
CREATE INDEX tm_projects_team_idx ON tm_projects (team_id);

CREATE TABLE tm_tasks (
    id UUID PRIMARY KEY,
    team_id UUID NOT NULL REFERENCES teams(id) ON DELETE CASCADE,
    project_id UUID NOT NULL REFERENCES tm_projects(id) ON DELETE CASCADE,
    task_no TEXT NOT NULL,
    external_no TEXT,
    title TEXT NOT NULL,
    task_type TEXT NOT NULL DEFAULT 'feature'
        CHECK (task_type IN ('requirement', 'feature', 'bugfix', 'optimization', 'testing', 'other')),
    description TEXT NOT NULL DEFAULT '',
    business_rules TEXT NOT NULL DEFAULT '',
    acceptance_criteria TEXT NOT NULL DEFAULT '',
    delivery_requirements TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL DEFAULT 'unassigned'
        CHECK (status IN ('unassigned', 'pending', 'in_progress', 'paused', 'pending_review', 'completed', 'cancelled')),
    priority TEXT NOT NULL DEFAULT 'medium'
        CHECK (priority IN ('urgent', 'high', 'medium', 'low')),
    progress INTEGER NOT NULL DEFAULT 0 CHECK (progress BETWEEN 0 AND 100),
    status_reason TEXT,
    parent_id UUID REFERENCES tm_tasks(id) ON DELETE SET NULL,
    created_by UUID REFERENCES users(id) ON DELETE SET NULL,
    assignee_id UUID REFERENCES users(id) ON DELETE SET NULL,
    reviewer_id UUID REFERENCES users(id) ON DELETE SET NULL,
    planned_start_at DATE,
    planned_end_at DATE,
    actual_completed_at TIMESTAMPTZ,
    archived_at TIMESTAMPTZ,
    deleted_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX tm_tasks_team_no_idx ON tm_tasks (team_id, task_no);
CREATE UNIQUE INDEX tm_tasks_team_external_idx ON tm_tasks (team_id, external_no) WHERE external_no IS NOT NULL;
CREATE INDEX tm_tasks_team_idx ON tm_tasks (team_id);
CREATE INDEX tm_tasks_project_idx ON tm_tasks (project_id);
CREATE INDEX tm_tasks_status_idx ON tm_tasks (status);
CREATE INDEX tm_tasks_assignee_idx ON tm_tasks (assignee_id);
CREATE INDEX tm_tasks_reviewer_idx ON tm_tasks (reviewer_id);
CREATE INDEX tm_tasks_creator_idx ON tm_tasks (created_by);
CREATE INDEX tm_tasks_parent_idx ON tm_tasks (parent_id);
CREATE INDEX tm_tasks_planned_end_idx ON tm_tasks (planned_end_at);

CREATE TABLE tm_task_collaborators (
    task_id UUID NOT NULL REFERENCES tm_tasks(id) ON DELETE CASCADE,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    added_by UUID REFERENCES users(id) ON DELETE SET NULL,
    added_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (task_id, user_id)
);
CREATE INDEX tm_task_collaborators_user_idx ON tm_task_collaborators (user_id);

CREATE TABLE tm_task_participants (
    task_id UUID NOT NULL REFERENCES tm_tasks(id) ON DELETE CASCADE,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    first_joined_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_joined_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    session_refs JSONB NOT NULL DEFAULT '[]'::jsonb,
    PRIMARY KEY (task_id, user_id)
);
CREATE INDEX tm_task_participants_user_idx ON tm_task_participants (user_id);

CREATE TABLE tm_task_dependencies (
    task_id UUID NOT NULL REFERENCES tm_tasks(id) ON DELETE CASCADE,
    depends_on_id UUID NOT NULL REFERENCES tm_tasks(id) ON DELETE CASCADE,
    created_by UUID REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (task_id, depends_on_id),
    CHECK (task_id <> depends_on_id)
);
CREATE INDEX tm_task_dependencies_dep_idx ON tm_task_dependencies (depends_on_id);

CREATE TABLE tm_task_progress (
    id UUID PRIMARY KEY,
    task_id UUID NOT NULL REFERENCES tm_tasks(id) ON DELETE CASCADE,
    reported_by UUID REFERENCES users(id) ON DELETE SET NULL,
    progress INTEGER NOT NULL CHECK (progress BETWEEN 0 AND 100),
    completed_work TEXT NOT NULL,
    remaining_work TEXT NOT NULL DEFAULT '',
    issues TEXT NOT NULL DEFAULT '',
    risks TEXT NOT NULL DEFAULT '',
    estimated_completion_at DATE,
    session_id TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX tm_task_progress_task_idx ON tm_task_progress (task_id, created_at DESC);

CREATE TABLE tm_task_reviews (
    id UUID PRIMARY KEY,
    task_id UUID NOT NULL REFERENCES tm_tasks(id) ON DELETE CASCADE,
    round INTEGER NOT NULL DEFAULT 1,
    submitter_id UUID REFERENCES users(id) ON DELETE SET NULL,
    submitted_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    delivery_note TEXT NOT NULL DEFAULT '',
    deliverables JSONB NOT NULL DEFAULT '[]'::jsonb,
    status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'approved', 'rejected')),
    reviewer_id UUID REFERENCES users(id) ON DELETE SET NULL,
    reviewed_at TIMESTAMPTZ,
    conclusion TEXT,
    comment TEXT,
    criteria_results JSONB,
    session_id TEXT
);
CREATE INDEX tm_task_reviews_task_idx ON tm_task_reviews (task_id, round DESC);
CREATE UNIQUE INDEX tm_task_reviews_pending_idx ON tm_task_reviews (task_id) WHERE status = 'pending';

CREATE TABLE tm_task_artifacts (
    id UUID PRIMARY KEY,
    task_id UUID NOT NULL REFERENCES tm_tasks(id) ON DELETE CASCADE,
    artifact_type TEXT NOT NULL
        CHECK (artifact_type IN ('source_code', 'code_commit', 'tech_doc', 'test_report', 'config_file', 'build_output', 'other')),
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    path_or_url TEXT NOT NULL DEFAULT '',
    repository TEXT NOT NULL DEFAULT '',
    branch TEXT NOT NULL DEFAULT '',
    commit_id TEXT NOT NULL DEFAULT '',
    version TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'deprecated', 'removed')),
    dedupe_key TEXT NOT NULL,
    created_by UUID REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_synced_at TIMESTAMPTZ,
    ai_session_id TEXT,
    tool_name TEXT
);
CREATE UNIQUE INDEX tm_task_artifacts_dedupe_idx ON tm_task_artifacts (task_id, dedupe_key);
CREATE INDEX tm_task_artifacts_task_idx ON tm_task_artifacts (task_id);

CREATE TABLE tm_task_sessions (
    id UUID PRIMARY KEY,
    task_id UUID NOT NULL REFERENCES tm_tasks(id) ON DELETE CASCADE,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    tool_name TEXT NOT NULL DEFAULT '',
    session_id TEXT NOT NULL,
    repository TEXT NOT NULL DEFAULT '',
    branch TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'idle', 'closed')),
    started_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_active_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (task_id, user_id, session_id)
);
CREATE INDEX tm_task_sessions_task_idx ON tm_task_sessions (task_id, last_active_at DESC);

CREATE TABLE tm_task_activities (
    id UUID PRIMARY KEY,
    task_id UUID NOT NULL REFERENCES tm_tasks(id) ON DELETE CASCADE,
    actor_id UUID REFERENCES users(id) ON DELETE SET NULL,
    actor_type TEXT NOT NULL DEFAULT 'user' CHECK (actor_type IN ('user', 'ai', 'system')),
    action TEXT NOT NULL,
    summary TEXT NOT NULL DEFAULT '',
    field TEXT,
    old_value JSONB,
    new_value JSONB,
    content TEXT,
    metadata JSONB NOT NULL DEFAULT '{}'::jsonb,
    session_id TEXT,
    tool_name TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX tm_task_activities_task_idx ON tm_task_activities (task_id, created_at DESC);

CREATE TABLE tm_idempotency (
    tool TEXT NOT NULL,
    team_id UUID NOT NULL REFERENCES teams(id) ON DELETE CASCADE,
    idempotency_key TEXT NOT NULL,
    user_id UUID REFERENCES users(id) ON DELETE SET NULL,
    request_hash TEXT NOT NULL,
    response JSONB NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (tool, team_id, idempotency_key)
);
