import React, { useCallback, useEffect, useMemo, useState } from 'react';
import { Link, NavLink, useNavigate, useSearchParams } from 'react-router-dom';
import { LayoutDashboard, Plus, RefreshCw } from 'lucide-react';
import { api } from '../api';
import Scene from '../components/Scene';
import { Button, Empty, Modal, Spinner } from '../components/ui';
import { useToast } from '../components/Toast';
import { useApp } from '../store';
import { TaskDetailView } from './TaskDetail';
import {
  ARTIFACT_STATUS_MAP,
  PRIORITIES,
  PRIORITY_MAP,
  STATUSES,
  STATUS_MAP,
  TYPES,
  MemberSelect,
  PriorityBadge,
  ProgressBar,
  StatCard,
  StatusBadge,
  TaskTitle,
  TypeBadge,
  fmtDay,
  fmtTime,
  priorityLabel,
  statusLabel,
  typeLabel,
  useMembers,
  useModalForm,
} from '../tasks/shared';
import '../tasks/tasks.css';

// ---------------------------------------------------------------------------
// shared navigation / fragments
// ---------------------------------------------------------------------------

const TABS = [
  { to: '/tasks', label: '工作台', end: true },
  { to: '/tasks/all', label: '任务列表' },
  { to: '/tasks/board', label: '看板' },
  { to: '/tasks/review', label: '待验收' },
  { to: '/tasks/stats', label: '统计' },
];

export function TaskNav() {
  return (
    <div className="tm-nav-tabs">
      {TABS.map((t) => (
        <NavLink key={t.to} to={t.to} end={t.end} className={({ isActive }) => `tm-nav-tab ${isActive ? 'active' : ''}`}>
          {t.label}
        </NavLink>
      ))}
    </div>
  );
}

/** Compact page head: title + actions on the first row (description on hover),
 *  module tabs on their own row underneath. */
function TaskHead({ title, desc, actions }) {
  return (
    <div className="tm-page-head">
      <div className="tm-page-head-top">
        <TaskTitle title={title} desc={desc} />
        {actions && <div className="tm-page-head-actions">{actions}</div>}
      </div>
      <TaskNav />
    </div>
  );
}

/** Compact page-number list: 1 … 4 5 6 … 32 */
function pageNumbers(cur, totalPages) {
  if (totalPages <= 7) return Array.from({ length: totalPages }, (_, i) => i + 1);
  const out = [1];
  const start = Math.max(2, cur - 1);
  const end = Math.min(totalPages - 1, cur + 1);
  if (start > 2) out.push('gap-left');
  for (let i = start; i <= end; i++) out.push(i);
  if (end < totalPages - 1) out.push('gap-right');
  out.push(totalPages);
  return out;
}

function MiniTaskRow({ t }) {
  return (
    <Link to={`/tasks/${t.id}`} className="tm-mini-row">
      <span className="tm-mini-no">{t.taskNo}</span>
      <StatusBadge status={t.status} />
      <PriorityBadge priority={t.priority} />
      <span className="tm-mini-title">{t.title}</span>
      <span className="tm-meta">{t.progress}%</span>
      <span className={`tm-meta ${t.overdue ? 'tm-overdue' : ''}`}>{fmtDay(t.plannedEndAt)}</span>
    </Link>
  );
}

function useProjects(includeArchived = false) {
  const [projects, setProjects] = useState([]);
  const reload = useCallback(async () => {
    try {
      setProjects(await api('tasks.projects.list', { includeArchived }));
    } catch {
      /* keep previous list */
    }
  }, [includeArchived]);
  useEffect(() => {
    reload();
  }, [reload]);
  return [projects, reload];
}

// ---------------------------------------------------------------------------
// project create / edit modal
// ---------------------------------------------------------------------------

function ProjectModal({ project, members, onClose, onDone }) {
  const editing = !!project;
  const [form, set] = useModalForm(
    {
      name: project?.name || '',
      key: project?.key || '',
      description: project?.description || '',
      ownerId: project?.ownerId || '',
      archived: !!project?.archivedAt,
    },
    true
  );
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const submit = async () => {
    setError('');
    if (!form.name.trim()) {
      setError('请填写项目名称');
      return;
    }
    setBusy(true);
    try {
      if (editing) {
        const body = { id: project.id };
        if (form.name.trim() !== (project.name || '')) body.name = form.name.trim();
        if (form.description !== (project.description || '')) body.description = form.description;
        if ((form.ownerId || null) !== (project.ownerId || null)) body.ownerId = form.ownerId || '';
        if (form.archived !== !!project.archivedAt) body.archived = form.archived;
        if (Object.keys(body).length > 1) await api('tasks.projects.update', body);
      } else {
        await api('tasks.projects.create', {
          name: form.name.trim(),
          key: form.key.trim() || undefined,
          description: form.description,
          ownerId: form.ownerId || undefined,
        });
      }
      onDone();
    } catch (e) {
      setError(e.message);
      setBusy(false);
    }
  };
  return (
    <Modal title={editing ? '编辑研发项目' : '新建研发项目'} onClose={onClose} width={500}>
      <div className="tm-form-fields">
        <label>
          项目名称 *
          <input value={form.name} onChange={(e) => set('name', e.target.value)} placeholder="例如：研发任务管理平台" />
        </label>
        {!editing && (
          <label>
            任务编号前缀（可选，2-10 位字母/数字，如 DEV、TASK）
            <input value={form.key} onChange={(e) => set('key', e.target.value.toUpperCase())} placeholder="留空则自动由项目名称生成" />
          </label>
        )}
        <label>
          项目说明
          <textarea value={form.description} onChange={(e) => set('description', e.target.value)} style={{ minHeight: 64 }} />
        </label>
        <label>
          项目负责人
          <MemberSelect value={form.ownerId} onChange={(v) => set('ownerId', v || '')} members={members} placeholder="默认当前用户" />
        </label>
        {editing && (
          <label style={{ flexDirection: 'row', alignItems: 'center', gap: 6 }}>
            <input type="checkbox" checked={form.archived} onChange={(e) => set('archived', e.target.checked)} />
            归档该项目
          </label>
        )}
        {error && <div className="error-text">{error}</div>}
      </div>
      <div className="modal-actions">
        <Button variant="secondary" onClick={onClose}>
          取消
        </Button>
        <Button onClick={submit} disabled={busy}>
          {editing ? '保存' : '创建项目'}
        </Button>
      </div>
    </Modal>
  );
}

// ---------------------------------------------------------------------------
// /tasks — personal workbench
// ---------------------------------------------------------------------------

export function TaskWorkbench() {
  const navigate = useNavigate();
  const toast = useToast();
  const { canWrite, isAdmin } = useApp();
  const members = useMembers();
  const [data, setData] = useState(null);
  const [error, setError] = useState(null);
  const [projectModal, setProjectModal] = useState(null); // {project: null|object}
  const [reloadKey, setReloadKey] = useState(0);

  useEffect(() => {
    let alive = true;
    api('tasks.dashboard', {})
      .then((d) => {
        if (alive) {
          setData(d);
          setError(null);
        }
      })
      .catch((e) => alive && setError(e));
    return () => {
      alive = false;
    };
  }, [reloadKey]);

  const reload = () => setReloadKey((k) => k + 1);

  if (error) {
    return (
      <Scene wide centered={false} title="研发工作台">
        <Empty>
          <p>{error.message}</p>
          <Button variant="secondary" small icon={<RefreshCw size={13} />} onClick={reload}>
            重试
          </Button>
        </Empty>
      </Scene>
    );
  }
  if (!data) {
    return (
      <Scene wide centered={false} title="研发工作台">
        <div style={{ padding: '40px 0', display: 'flex', justifyContent: 'center' }}>
          <Spinner />
        </div>
      </Scene>
    );
  }

  const p = data.personal || {};
  const projects = data.projects || [];
  const sections = [
    { key: 'assigned', title: '我负责的任务', items: p.assigned || [], more: '/tasks/all?assigneeId=me', hint: '待开始、进行中、已暂停、待验收' },
    { key: 'pendingReview', title: '待我验收', items: p.pendingReview || [], more: '/tasks/review' },
    { key: 'overdue', title: '已逾期', items: p.overdue || [], more: '/tasks/all?assigneeId=me' },
    { key: 'dueSoon', title: '即将到期（3 天内）', items: p.dueSoon || [], more: '/tasks/all?assigneeId=me' },
    { key: 'participating', title: '我参与的', items: p.participating || [], more: '/tasks/all?participantId=me' },
    { key: 'created', title: '我创建的', items: p.created || [], more: '/tasks/all' },
  ];
  const hasAny = sections.some((s) => s.items.length > 0);
  const canManageProject = (proj) =>
    canWrite && (isAdmin || proj.ownerId === data.personal.userId || proj.createdBy === data.personal.userId);

  return (
    <Scene fill compact bare wide centered={false} title="研发工作台">
      <TaskHead
        title="研发工作台"
        desc="个人待办、验收任务与项目研发进展总览"
        actions={
          canWrite && (
            <Button small icon={<Plus size={14} />} onClick={() => navigate('/tasks/new')}>
              新建任务
            </Button>
          )
        }
      />
      <div className="tm-kpi-grid">
        <StatCard label="我创建的" value={p.createdCount ?? 0} color="#4e5c6e" />
        <StatCard label="我负责的" value={p.assignedCount ?? 0} color="#0366d6" />
        <StatCard label="我参与的" value={p.participatingCount ?? 0} color="#8b5cf6" />
        <StatCard label="进行中" value={p.inProgressCount ?? 0} color="#f08a24" />
        <StatCard label="待我验收" value={p.pendingReviewCount ?? 0} color="#0891b2" />
        <StatCard label="即将到期" value={p.dueSoonCount ?? 0} color="#f08a24" />
        <StatCard label="已逾期" value={p.overdueCount ?? 0} color={p.overdueCount ? '#ed2651' : '#8796a5'} />
        <StatCard label="已完成" value={p.completedCount ?? 0} color="#16a34a" />
      </div>
      <div className="tm-fill-scroll">
        <div className="tm-section-title">
          <span>我的任务</span>
        </div>
        {!hasAny ? (
          <Empty>
            <p>当前没有与你相关的研发任务。</p>
            {canWrite && (
              <Button small icon={<Plus size={14} />} onClick={() => navigate('/tasks/new')}>
                新建任务
              </Button>
            )}
          </Empty>
        ) : (
          <div className="tm-grid-2">
            {sections
              .filter((s) => s.items.length > 0)
              .map((s) => (
                <div key={s.key} className="tm-panel">
                  <div className="tm-panel-title">
                    <span>
                      {s.title} <span className="tm-count">{s.items.length}</span>
                    </span>
                    <Link to={s.more} className="tm-meta" style={{ textDecoration: 'none' }}>
                      查看全部 →
                    </Link>
                  </div>
                  <div className="tm-mini-list">
                    {s.items.slice(0, 8).map((t) => (
                      <MiniTaskRow key={t.id} t={t} />
                    ))}
                  </div>
                </div>
              ))}
          </div>
        )}

        <div className="tm-section-title">
          <span>研发项目（{projects.length}）</span>
          {canWrite && (
            <Button variant="secondary" small icon={<Plus size={13} />} onClick={() => setProjectModal({ project: null })}>
              新建项目
            </Button>
          )}
        </div>
        {projects.length === 0 ? (
          <Empty>
            <p>还没有研发项目。项目用于组织任务并生成任务编号（如 TASK-0001）。</p>
            {canWrite && (
              <Button small icon={<Plus size={14} />} onClick={() => setProjectModal({ project: null })}>
                新建项目
              </Button>
            )}
          </Empty>
        ) : (
          <div className="tm-grid-3">
            {projects.map((proj) => (
              <div key={proj.id} className="tm-panel tm-project-card">
                <div className="tm-project-head">
                  <div style={{ minWidth: 0 }}>
                    <div>
                      <span className="tm-project-key">{proj.key}</span>
                      <span className="tm-project-name">{proj.name}</span>
                    </div>
                    <div className="tm-meta" style={{ marginTop: 2 }}>
                      负责人：{proj.ownerName || '—'}
                    </div>
                  </div>
                  {canManageProject(proj) && (
                    <Button variant="secondary" small onClick={() => setProjectModal({ project: proj })}>
                      编辑
                    </Button>
                  )}
                </div>
                {proj.description && <p className="tm-project-desc">{proj.description}</p>}
                <div>
                  <div style={{ display: 'flex', alignItems: 'baseline', gap: 8 }}>
                    <span className="tm-big-rate">{proj.completionRate}%</span>
                    <span className="tm-meta">完成率（{proj.completed}/{Math.max(0, proj.total - proj.cancelled)} 有效任务）</span>
                  </div>
                  <ProgressBar value={proj.completionRate} color={proj.completionRate >= 100 ? '#16a34a' : undefined} />
                </div>
                <div className="tm-project-stats">
                  <span className="tm-stat-pill">总任务 {proj.total}</span>
                  <span className="tm-stat-pill">待分配 {proj.unassigned}</span>
                  <span className="tm-stat-pill">待开始 {proj.pending}</span>
                  <span className="tm-stat-pill">进行中 {proj.inProgress}</span>
                  <span className="tm-stat-pill">待验收 {proj.pendingReview}</span>
                  <span className="tm-stat-pill">已完成 {proj.completed}</span>
                  {proj.overdue > 0 && <span className="tm-stat-pill danger">逾期 {proj.overdue}</span>}
                </div>
                {proj.memberStats?.length > 0 && (
                  <div>
                    <div className="tm-info-label" style={{ marginBottom: 4 }}>成员任务</div>
                    <div className="tm-members-row">
                      {proj.memberStats.map((m) => (
                        <span key={m.userId}>
                          {m.name}：{m.total} 项（进行中 {m.inProgress}，已完成 {m.completed}
                          {m.overdue > 0 ? `，逾期 ${m.overdue}` : ''}）
                        </span>
                      ))}
                    </div>
                  </div>
                )}
                <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}>
                  <span className="tm-meta">编号前缀 {proj.key}</span>
                  <Link to={`/tasks/all?project=${proj.id}`} className="tm-meta" style={{ textDecoration: 'none', color: 'var(--accent)' }}>
                    查看项目任务 →
                  </Link>
                </div>
              </div>
            ))}
          </div>
        )}
      </div>

      {projectModal && (
        <ProjectModal
          project={projectModal.project}
          members={members}
          onClose={() => setProjectModal(null)}
          onDone={() => {
            setProjectModal(null);
            toast(projectModal.project ? '项目已更新' : '项目已创建');
            reload();
          }}
        />
      )}
    </Scene>
  );
}

// ---------------------------------------------------------------------------
// /tasks/all — list with filters
// ---------------------------------------------------------------------------

export function TaskList() {
  const navigate = useNavigate();
  const toast = useToast();
  const { canWrite } = useApp();
  const members = useMembers();
  const [projects] = useProjects();
  const [sp] = useSearchParams();
  const [filters, setFilters] = useState(() => ({
    search: '',
    project: sp.get('project') || '',
    status: sp.get('status') || '',
    priority: '',
    type: '',
    assigneeId: sp.get('assigneeId') || '',
    participantId: sp.get('participantId') || '',
    includeArchived: false,
    sort: 'updatedAt',
    direction: 'desc',
    page: 1,
    pageSize: 10,
  }));
  const [res, setRes] = useState(null);
  const [loading, setLoading] = useState(true);

  const patch = (key, value) => setFilters((f) => ({ ...f, [key]: value, page: key === 'page' ? value : 1 }));

  useEffect(() => {
    let alive = true;
    setLoading(true);
    const timer = setTimeout(async () => {
      try {
        const body = {
          page: filters.page,
          pageSize: filters.pageSize,
          sort: filters.sort,
          direction: filters.direction,
        };
        if (filters.search.trim()) body.search = filters.search.trim();
        if (filters.project) body.project = filters.project;
        if (filters.status) body.status = filters.status;
        if (filters.priority) body.priority = filters.priority;
        if (filters.type) body.type = filters.type;
        if (filters.assigneeId) body.assigneeId = filters.assigneeId;
        if (filters.participantId) body.participantId = filters.participantId;
        if (filters.includeArchived) body.includeArchived = true;
        const r = await api('tasks.list', body);
        if (alive) {
          setRes(r);
          setLoading(false);
        }
      } catch (e) {
        if (alive) {
          setLoading(false);
          toast(e.message, 'error');
        }
      }
    }, 200);
    return () => {
      alive = false;
      clearTimeout(timer);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [filters]);

  const items = res?.items || [];
  const total = res?.total || 0;
  const pageSize = res?.pageSize || filters.pageSize;
  const pages = Math.max(1, Math.ceil(total / pageSize));
  const curPage = Math.min(filters.page, pages);
  // If the current page emptied out (e.g. filters narrowed), fall back to the last valid page.
  useEffect(() => {
    if (res && filters.page > pages) setFilters((f) => ({ ...f, page: pages }));
  }, [res, filters.page, pages]);
  const filterDirty =
    !!filters.search ||
    !!filters.project ||
    !!filters.status ||
    !!filters.priority ||
    !!filters.type ||
    !!filters.assigneeId ||
    !!filters.participantId ||
    filters.includeArchived ||
    filters.sort !== 'updatedAt' ||
    filters.direction !== 'desc';
  const reset = () =>
    setFilters({
      search: '',
      project: '',
      status: '',
      priority: '',
      type: '',
      assigneeId: '',
      participantId: '',
      includeArchived: false,
      sort: 'updatedAt',
      direction: 'desc',
      page: 1,
      pageSize: 10,
    });

  return (
    <Scene fill compact bare wide centered={false} title="研发任务列表">
      <TaskHead
        title="研发任务"
        desc="按项目、状态、优先级、类型、负责人等条件筛选全部研发任务"
        actions={
          canWrite && (
            <Button small icon={<Plus size={14} />} onClick={() => navigate('/tasks/new')}>
              新建任务
            </Button>
          )
        }
      />

      <div className="tm-toolbar tm-toolbar-compact">
        <input
          className="tm-search"
          value={filters.search}
          onChange={(e) => patch('search', e.target.value)}
          placeholder="搜索编号、标题、外部编号、描述…"
        />
        <select value={filters.project} onChange={(e) => patch('project', e.target.value)} aria-label="项目">
          <option value="">全部项目</option>
          {projects.map((p) => (
            <option key={p.id} value={p.id}>
              {p.key} · {p.name}
            </option>
          ))}
        </select>
        <select value={filters.status} onChange={(e) => patch('status', e.target.value)} aria-label="状态">
          <option value="">全部状态</option>
          {STATUSES.map((s) => (
            <option key={s.value} value={s.value}>
              {s.label}
            </option>
          ))}
        </select>
        <select value={filters.priority} onChange={(e) => patch('priority', e.target.value)} aria-label="优先级">
          <option value="">全部优先级</option>
          {PRIORITIES.map((s) => (
            <option key={s.value} value={s.value}>
              {s.label}
            </option>
          ))}
        </select>
        <select value={filters.type} onChange={(e) => patch('type', e.target.value)} aria-label="类型">
          <option value="">全部类型</option>
          {TYPES.map((s) => (
            <option key={s.value} value={s.value}>
              {s.label}
            </option>
          ))}
        </select>
        <select value={filters.assigneeId} onChange={(e) => patch('assigneeId', e.target.value)} aria-label="负责人">
          <option value="">全部负责人</option>
          <option value="me">我负责的</option>
          {members.map((m) => (
            <option key={m.id} value={m.id}>
              负责人：{m.name}
            </option>
          ))}
        </select>
        <select value={filters.participantId} onChange={(e) => patch('participantId', e.target.value)} aria-label="参与人">
          <option value="">全部参与人</option>
          <option value="me">我参与的</option>
          {members.map((m) => (
            <option key={m.id} value={m.id}>
              参与人：{m.name}
            </option>
          ))}
        </select>
      </div>

      <div className="tm-table-wrap tm-table-flex">
        <table className="tm-table">
          <thead>
            <tr>
              <th>编号</th>
              <th>标题</th>
              <th>类型</th>
              <th>状态</th>
              <th>优先级</th>
              <th>负责人</th>
              <th>验收人</th>
              <th style={{ width: 110 }}>进度</th>
              <th>计划完成</th>
              <th>更新时间</th>
            </tr>
          </thead>
          <tbody>
            {items.map((t) => (
              <tr key={t.id}>
                <td className="tm-no">
                  <Link to={`/tasks/${t.id}`}>{t.taskNo}</Link>
                </td>
                <td>
                  <Link to={`/tasks/${t.id}`} className="tm-task-title">
                    {t.title}
                    {t.archivedAt && <span className="tm-tag danger">已归档</span>}
                    {t.overdue && <span className="tm-tag danger">逾期</span>}
                    {t.blockersCount > 0 && <span className="tm-tag">阻塞 {t.blockersCount}</span>}
                    {t.subtaskCount > 0 && <span className="tm-tag">子任务 {t.subtaskCount}</span>}
                  </Link>
                </td>
                <td>
                  <TypeBadge type={t.type} />
                </td>
                <td>
                  <StatusBadge status={t.status} />
                </td>
                <td>
                  <PriorityBadge priority={t.priority} />
                </td>
                <td>{t.assigneeName || <span className="muted">未分配</span>}</td>
                <td>{t.reviewerName || <span className="muted">—</span>}</td>
                <td>
                  <div style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
                    <ProgressBar value={t.progress} />
                    <span className="tm-meta" style={{ width: 34 }}>
                      {t.progress}%
                    </span>
                  </div>
                </td>
                <td className={t.overdue ? 'tm-overdue' : ''}>{fmtDay(t.plannedEndAt)}</td>
                <td className="tm-meta">{fmtTime(t.updatedAt)}</td>
              </tr>
            ))}
            {!loading && items.length === 0 && (
              <tr>
                <td colSpan={10}>
                  <div className="tm-meta" style={{ textAlign: 'center', padding: '24px 0' }}>
                    没有符合条件的任务
                  </div>
                </td>
              </tr>
            )}
          </tbody>
        </table>
      </div>
      <div className="tm-list-foot">
        <div className="tm-list-foot-left">
          <span className="tm-meta">
            共 {total} 条任务{loading ? ' · 加载中…' : ''}
          </span>
          <label className="tm-page-size" title="每页显示条数">
            每页
            <select value={filters.pageSize} onChange={(e) => patch('pageSize', Number(e.target.value))}>
              {[10, 20, 50, 100].map((n) => (
                <option key={n} value={n}>
                  {n} 条
                </option>
              ))}
            </select>
          </label>
          <label className="tm-check" title="包含已归档的任务">
            <input type="checkbox" checked={filters.includeArchived} onChange={(e) => patch('includeArchived', e.target.checked)} />
            含已归档
          </label>
          {filterDirty && (
            <Button variant="secondary" small onClick={reset}>
              重置筛选
            </Button>
          )}
        </div>
        <div className="tm-pagination">
          <select
            className="tm-sort-select"
            value={`${filters.sort}:${filters.direction}`}
            onChange={(e) => {
              const [sort, direction] = e.target.value.split(':');
              setFilters((f) => ({ ...f, sort, direction, page: 1 }));
            }}
            aria-label="排序"
          >
            <option value="updatedAt:desc">排序：最近更新</option>
            <option value="createdAt:desc">排序：最近创建</option>
            <option value="plannedEndAt:asc">排序：计划完成（近→远）</option>
            <option value="priority:asc">排序：优先级（高→低）</option>
            <option value="taskNo:asc">排序：任务编号</option>
            <option value="title:asc">排序：标题</option>
          </select>
          <button
            type="button"
            className="tm-page-btn"
            disabled={curPage <= 1}
            onClick={() => patch('page', curPage - 1)}
            aria-label="上一页"
          >
            ‹
          </button>
          {pageNumbers(curPage, pages).map((n) =>
            typeof n === 'number' ? (
              <button
                key={n}
                type="button"
                className={`tm-page-btn ${n === curPage ? 'active' : ''}`}
                onClick={() => patch('page', n)}
                aria-current={n === curPage ? 'page' : undefined}
              >
                {n}
              </button>
            ) : (
              <span key={n} className="tm-page-gap">
                …
              </span>
            )
          )}
          <button
            type="button"
            className="tm-page-btn"
            disabled={curPage >= pages}
            onClick={() => patch('page', curPage + 1)}
            aria-label="下一页"
          >
            ›
          </button>
          <span className="tm-meta">
            第 {curPage} / {pages} 页
          </span>
        </div>
      </div>
    </Scene>
  );
}

// ---------------------------------------------------------------------------
// /tasks/board — kanban by status
// ---------------------------------------------------------------------------

export function TaskBoard() {
  const navigate = useNavigate();
  const toast = useToast();
  const { user, canWrite } = useApp();
  const [projects] = useProjects();
  const [project, setProject] = useState('');
  const [mine, setMine] = useState(false);
  const [items, setItems] = useState(null);

  useEffect(() => {
    let alive = true;
    const body = { pageSize: 200, sort: 'plannedEndAt', direction: 'asc' };
    if (project) body.project = project;
    if (mine && user?.id) body.assigneeId = user.id;
    api('tasks.list', body)
      .then((r) => alive && setItems(r.items))
      .catch((e) => alive && toast(e.message, 'error'));
    return () => {
      alive = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [project, mine, user?.id]);

  const grouped = useMemo(() => {
    const map = Object.fromEntries(STATUSES.map((s) => [s.value, []]));
    (items || []).forEach((t) => {
      (map[t.status] || (map[t.status] = [])).push(t);
    });
    return map;
  }, [items]);

  return (
    <Scene fill compact bare wide centered={false} title="研发任务看板">
      <TaskHead
        title="研发任务看板"
        desc="按任务状态分列展示，点击卡片查看详情并执行流转、进度、验收等操作"
        actions={
          canWrite && (
            <Button small icon={<Plus size={14} />} onClick={() => navigate('/tasks/new')}>
              新建任务
            </Button>
          )
        }
      />
      <div className="tm-toolbar tm-toolbar-compact">
        <select value={project} onChange={(e) => setProject(e.target.value)} aria-label="项目">
          <option value="">全部项目</option>
          {projects.map((p) => (
            <option key={p.id} value={p.id}>
              {p.key} · {p.name}
            </option>
          ))}
        </select>
        <label className="tm-check">
          <input type="checkbox" checked={mine} onChange={(e) => setMine(e.target.checked)} />
          只看我负责的
        </label>
        <span className="tm-toolbar-spacer" />
        {items && <span className="tm-meta">共 {items.length} 条任务（最多显示 200 条）</span>}
      </div>
      {!items ? (
        <div style={{ padding: '40px 0', display: 'flex', justifyContent: 'center' }}>
          <Spinner />
        </div>
      ) : (
        <div className="tm-board">
          {STATUSES.map((s) => {
            const list = grouped[s.value] || [];
            return (
              <div key={s.value} className="tm-board-col">
                <div className="tm-board-head" style={{ color: s.color }}>
                  <span>{s.label}</span>
                  <span className="tm-count">{list.length}</span>
                </div>
                {list.length === 0 && <div className="tm-board-empty">暂无任务</div>}
                {list.map((t) => (
                  <Link key={t.id} to={`/tasks/${t.id}`} className="tm-board-card">
                    <div className="tm-board-card-meta">
                      <span className="tm-no" style={{ fontFamily: 'var(--mono)', fontSize: 11, color: 'var(--text-tertiary)' }}>
                        {t.taskNo}
                      </span>
                      <PriorityBadge priority={t.priority} />
                      {t.overdue && <span className="tm-tag danger">逾期</span>}
                      {t.blockersCount > 0 && <span className="tm-tag">阻塞 {t.blockersCount}</span>}
                    </div>
                    <div className="tm-board-card-title">{t.title}</div>
                    <div style={{ marginBottom: 6 }}>
                      <ProgressBar value={t.progress} />
                    </div>
                    <div className="tm-board-card-meta">
                      <TypeBadge type={t.type} />
                      <span>{t.assigneeName || '未分配'}</span>
                      <span className={t.overdue ? 'tm-overdue' : ''}>{fmtDay(t.plannedEndAt)}</span>
                    </div>
                  </Link>
                ))}
              </div>
            );
          })}
        </div>
      )}
    </Scene>
  );
}

// ---------------------------------------------------------------------------
// /tasks/review — acceptance queue
// ---------------------------------------------------------------------------

export function TaskReview() {
  const toast = useToast();
  const [items, setItems] = useState(null);
  const [selected, setSelected] = useState(null);

  const load = useCallback(async () => {
    try {
      const r = await api('tasks.list', { status: 'pending_review', pageSize: 200, sort: 'updatedAt', direction: 'asc' });
      setItems(r.items);
      setSelected((cur) => (cur && r.items.some((i) => i.id === cur) ? cur : r.items[0]?.id || null));
    } catch (e) {
      toast(e.message, 'error');
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    load();
  }, [load]);

  return (
    <Scene fill compact bare wide centered={false} title="待验收任务">
      <TaskHead title="交付验收" desc="待验收任务按提交时间排序；在右侧查看交付说明、交付物、验收标准与研发产物，并给出通过或退回结论" />
      <div className="tm-review-layout">
        <div className="tm-review-list">
          {!items ? (
            <div style={{ padding: 20, display: 'flex', justifyContent: 'center' }}>
              <Spinner />
            </div>
          ) : items.length === 0 ? (
            <div style={{ padding: 16 }} className="tm-meta">
              当前没有待验收的任务
            </div>
          ) : (
            items.map((t) => (
              <div key={t.id} className={`tm-review-item ${selected === t.id ? 'active' : ''}`} onClick={() => setSelected(t.id)} role="button" tabIndex={0} onKeyDown={(e) => e.key === 'Enter' && setSelected(t.id)}>
                <div className="tm-board-card-meta">
                  <span style={{ fontFamily: 'var(--mono)', fontSize: 11 }}>{t.taskNo}</span>
                  <PriorityBadge priority={t.priority} />
                  {t.overdue && <span className="tm-tag danger">逾期</span>}
                </div>
                <div className="tm-review-item-title">{t.title}</div>
                <div className="tm-item-sub">
                  {t.projectName} · 负责人 {t.assigneeName || '未分配'} · 验收人 {t.reviewerName || '未指定'}
                </div>
              </div>
            ))
          )}
        </div>
        <div className="tm-review-main">
          {selected ? (
            <TaskDetailView id={selected} embedded onChanged={load} />
          ) : (
            <Empty>
              <p>从左侧选择一个待验收任务</p>
            </Empty>
          )}
        </div>
      </div>
    </Scene>
  );
}

// ---------------------------------------------------------------------------
// /tasks/stats — project statistics
// ---------------------------------------------------------------------------

export function TaskStats() {
  const [data, setData] = useState(null);
  const [error, setError] = useState(null);
  useEffect(() => {
    api('tasks.dashboard', {})
      .then(setData)
      .catch(setError);
  }, []);

  if (error) return <Empty>{error.message}</Empty>;
  if (!data) {
    return (
      <Scene wide centered={false} title="研发统计">
        <div style={{ padding: '40px 0', display: 'flex', justifyContent: 'center' }}>
          <Spinner />
        </div>
      </Scene>
    );
  }
  const projects = data.projects || [];
  const sum = (key) => projects.reduce((a, p) => a + (p[key] || 0), 0);
  const total = sum('total');
  const completed = sum('completed');
  const cancelled = sum('cancelled');
  const overdue = sum('overdue');
  const inProgress = sum('inProgress');
  const pendingReview = sum('pendingReview');
  const active = total - cancelled;
  const overallRate = active > 0 ? Math.round((completed * 1000) / active) / 10 : 0;
  const statusKeys = [
    ['unassigned', '待分配'],
    ['pending', '待开始'],
    ['in_progress', '进行中'],
    ['paused', '已暂停'],
    ['pending_review', '待验收'],
    ['completed', '已完成'],
    ['cancelled', '已取消'],
  ];

  return (
    <Scene fill compact bare wide centered={false} title="研发统计">
      <TaskHead title="研发统计" desc="按项目汇总任务状态分布、完成率、优先级与类型分布以及成员任务统计（不含已归档任务）" />

      <div className="tm-fill-scroll">
        <div className="tm-kpi-grid">
        <StatCard label="研发项目" value={projects.length} />
        <StatCard label="任务总数" value={total} />
        <StatCard label="进行中" value={inProgress} color="#f08a24" />
        <StatCard label="待验收" value={pendingReview} color="#0891b2" />
        <StatCard label="已完成" value={completed} color="#16a34a" />
        <StatCard label="已逾期" value={overdue} color={overdue ? '#ed2651' : '#8796a5'} />
        <StatCard label="整体完成率" value={`${overallRate}%`} color="#0366d6" hint={`${completed}/${active} 有效任务`} />
      </div>

      {projects.length === 0 ? (
        <Empty>暂无研发项目</Empty>
      ) : (
        <div className="tm-grid-2">
          {projects.map((p) => {
            const activeP = Math.max(0, p.total - p.cancelled);
            return (
              <div key={p.id} className="tm-panel">
                <div className="tm-project-head">
                  <div>
                    <span className="tm-project-key">{p.key}</span>
                    <span className="tm-project-name">{p.name}</span>
                    <div className="tm-meta" style={{ marginTop: 2 }}>
                      负责人：{p.ownerName || '—'} · 任务 {p.total} 项
                    </div>
                  </div>
                  <div style={{ textAlign: 'right' }}>
                    <div className="tm-big-rate" style={{ color: p.completionRate >= 100 ? '#16a34a' : 'var(--text)' }}>
                      {p.completionRate}%
                    </div>
                    <div className="tm-meta">完成率</div>
                  </div>
                </div>

                <div style={{ marginTop: 10 }}>
                  <div className="tm-bar">
                    {statusKeys.map(([key, label]) => {
                      const count = p[key] || 0;
                      if (!count) return null;
                      const color = STATUS_MAP[key]?.color || '#8796a5';
                      return <span key={key} title={`${label} ${count}`} style={{ width: `${(count / Math.max(1, p.total)) * 100}%`, background: color }} />;
                    })}
                  </div>
                  <div className="tm-legend">
                    {statusKeys
                      .filter(([key]) => (p[key] || 0) > 0)
                      .map(([key, label]) => (
                        <span key={key}>
                          <i style={{ background: STATUS_MAP[key]?.color }} />
                          {label} {p[key]}
                        </span>
                      ))}
                    {p.overdue > 0 && <span style={{ color: 'var(--danger)' }}>逾期 {p.overdue}</span>}
                  </div>
                </div>

                <div className="tm-grid-3" style={{ marginTop: 12, gap: 12 }}>
                  <div>
                    <div className="tm-info-label" style={{ marginBottom: 4 }}>按优先级</div>
                    <div className="tm-project-stats">
                      {PRIORITIES.map((pr) => (
                        <span key={pr.value} className="tm-stat-pill" style={{ color: p.byPriority?.[pr.value] ? pr.color : undefined }}>
                          {pr.label} {p.byPriority?.[pr.value] || 0}
                        </span>
                      ))}
                    </div>
                  </div>
                  <div>
                    <div className="tm-info-label" style={{ marginBottom: 4 }}>按类型</div>
                    <div className="tm-project-stats">
                      {TYPES.map((ty) => (
                        <span key={ty.value} className="tm-stat-pill">
                          {ty.label} {p.byType?.[ty.value] || 0}
                        </span>
                      ))}
                    </div>
                  </div>
                </div>

                {p.memberStats?.length > 0 && (
                  <div style={{ marginTop: 12 }}>
                    <div className="tm-info-label" style={{ marginBottom: 4 }}>成员任务统计（按负责人）</div>
                    <table className="tm-stat-table">
                      <thead>
                        <tr>
                          <th>成员</th>
                          <th>负责任务</th>
                          <th>进行中</th>
                          <th>待验收</th>
                          <th>已完成</th>
                          <th>逾期</th>
                        </tr>
                      </thead>
                      <tbody>
                        {p.memberStats.map((m) => (
                          <tr key={m.userId}>
                            <td>{m.name}</td>
                            <td>{m.total}</td>
                            <td>{m.inProgress}</td>
                            <td>{m.pendingReview}</td>
                            <td>{m.completed}</td>
                            <td className={m.overdue > 0 ? 'tm-overdue' : ''}>{m.overdue}</td>
                          </tr>
                        ))}
                      </tbody>
                    </table>
                  </div>
                )}
                <div style={{ marginTop: 10 }}>
                  <Link to={`/tasks/all?project=${p.id}`} className="tm-meta" style={{ color: 'var(--accent)', textDecoration: 'none' }}>
                    查看项目任务 →
                  </Link>
                </div>
              </div>
            );
          })}
        </div>
      )}
      </div>
    </Scene>
  );
}
