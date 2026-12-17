import React, { useCallback, useEffect, useMemo, useState } from 'react';
import { Link, useNavigate, useParams } from 'react-router-dom';
import { MessageSquare, Plus, Trash2 } from 'lucide-react';
import { api } from '../api';
import Scene from '../components/Scene';
import { Button, ConfirmModal, Empty, Modal, Spinner } from '../components/ui';
import { useToast } from '../components/Toast';
import { useApp } from '../store';
import {
  ARTIFACT_STATUS_MAP,
  ARTIFACT_TYPES,
  PRIORITIES,
  TYPES,
  Badge,
  MemberSelect,
  PriorityBadge,
  ProgressBar,
  StatusBadge,
  TypeBadge,
  activityLabel,
  artifactTypeLabel,
  fmtDay,
  fmtTime,
  useMembers,
  useModalForm,
} from '../tasks/shared';
import '../tasks/tasks.css';

// ---------------------------------------------------------------------------
// small form helpers
// ---------------------------------------------------------------------------

function Msg({ error }) {
  if (!error) return null;
  return <div className="error-text">{error}</div>;
}

function Actions({ children }) {
  return <div className="modal-actions">{children}</div>;
}

function parseJsonField(text, label) {
  const t = (text || '').trim();
  if (!t) return null;
  try {
    return JSON.parse(t);
  } catch (e) {
    throw new Error(`${label}不是合法的 JSON：${e.message}`);
  }
}

// ---------------------------------------------------------------------------
// modals
// ---------------------------------------------------------------------------

function AssignModal({ task, members, onClose, onDone }) {
  const [form, set] = useModalForm(
    {
      assigneeId: task.assigneeId || '',
      reviewerId: task.reviewerId || '',
      collaborators: (task.collaborators || []).map((c) => c.id),
      priority: task.priority || 'medium',
      plannedStartAt: task.plannedStartAt || '',
      plannedEndAt: task.plannedEndAt || '',
      reason: '',
    },
    true
  );
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const toggleCollab = (id) =>
    set('collaborators', form.collaborators.includes(id) ? form.collaborators.filter((x) => x !== id) : [...form.collaborators, id]);

  const submit = async () => {
    setError('');
    setBusy(true);
    try {
      const body = { id: task.id };
      if ((form.assigneeId || null) !== (task.assigneeId || null)) body.assigneeId = form.assigneeId || '';
      if ((form.reviewerId || null) !== (task.reviewerId || null)) body.reviewerId = form.reviewerId || '';
      const oldCollab = (task.collaborators || []).map((c) => c.id).sort().join(',');
      if ([...form.collaborators].sort().join(',') !== oldCollab) body.collaboratorIds = form.collaborators;
      if (form.priority !== task.priority) body.priority = form.priority;
      if ((form.plannedStartAt || '') !== (task.plannedStartAt || '')) body.plannedStartAt = form.plannedStartAt || '';
      if ((form.plannedEndAt || '') !== (task.plannedEndAt || '')) body.plannedEndAt = form.plannedEndAt || '';
      if (form.reason.trim()) body.reason = form.reason.trim();
      if (Object.keys(body).length > 1) await api('tasks.assign', body);
      onDone();
    } catch (e) {
      setError(e.message);
      setBusy(false);
    }
  };

  return (
    <Modal title="分配任务 / 协作设置" onClose={onClose} width={560}>
      <div className="tm-form-fields">
        <label>
          负责人
          <MemberSelect value={form.assigneeId} onChange={(v) => set('assigneeId', v || '')} members={members} placeholder="未分配" />
        </label>
        <label>
          验收人（不能与负责人相同；留空则由管理员/项目负责人验收）
          <MemberSelect
            value={form.reviewerId}
            onChange={(v) => set('reviewerId', v || '')}
            members={members}
            placeholder="未指定"
            exclude={form.assigneeId ? [form.assigneeId] : []}
          />
        </label>
        <div>
          <div className="field-label" style={{ marginBottom: 6 }}>
            协作人
          </div>
          <div className="tm-check-list">
            {(members || []).map((m) => (
              <label key={m.id} style={{ flexDirection: 'row', alignItems: 'center', gap: 5, fontWeight: 400 }}>
                <input type="checkbox" checked={form.collaborators.includes(m.id)} onChange={() => toggleCollab(m.id)} />
                {m.name}
              </label>
            ))}
          </div>
        </div>
        <div className="tm-form-grid">
          <label>
            优先级
            <select value={form.priority} onChange={(e) => set('priority', e.target.value)}>
              {PRIORITIES.map((p) => (
                <option key={p.value} value={p.value}>
                  {p.label}
                </option>
              ))}
            </select>
          </label>
          <label>
            计划开始日期
            <input type="date" value={form.plannedStartAt} onChange={(e) => set('plannedStartAt', e.target.value)} />
          </label>
          <label>
            计划完成日期
            <input type="date" value={form.plannedEndAt} onChange={(e) => set('plannedEndAt', e.target.value)} />
          </label>
        </div>
        <label>
          分配说明（记录到时间线）
          <input value={form.reason} onChange={(e) => set('reason', e.target.value)} placeholder="可选" />
        </label>
        <Msg error={error} />
      </div>
      <Actions>
        <Button variant="secondary" onClick={onClose}>
          取消
        </Button>
        <Button onClick={submit} disabled={busy}>
          保存
        </Button>
      </Actions>
    </Modal>
  );
}

function ProgressModal({ task, onClose, onDone }) {
  const [form, set] = useModalForm(
    {
      progress: task.progress ?? 0,
      completedWork: '',
      remainingWork: '',
      issues: '',
      risks: '',
      estimatedCompletionAt: '',
    },
    true
  );
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const submit = async () => {
    setError('');
    if (!form.completedWork.trim()) {
      setError('请填写本次完成内容');
      return;
    }
    setBusy(true);
    try {
      await api('tasks.progress', {
        id: task.id,
        progress: Number(form.progress),
        completedWork: form.completedWork.trim(),
        remainingWork: form.remainingWork,
        issues: form.issues,
        risks: form.risks,
        estimatedCompletionAt: form.estimatedCompletionAt || '',
      });
      onDone();
    } catch (e) {
      setError(e.message);
      setBusy(false);
    }
  };
  return (
    <Modal title="更新任务进度" onClose={onClose} width={540}>
      <div className="tm-form-fields">
        <label>
          完成比例（0-100）
          <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
            <input
              type="range"
              min="0"
              max="100"
              step="5"
              value={form.progress}
              onChange={(e) => set('progress', e.target.value)}
              style={{ border: 0, padding: 0 }}
            />
            <input
              type="number"
              min="0"
              max="100"
              value={form.progress}
              onChange={(e) => set('progress', e.target.value)}
              style={{ width: 80 }}
            />
            <span>%</span>
          </div>
        </label>
        <label>
          本次完成内容 *
          <textarea value={form.completedWork} onChange={(e) => set('completedWork', e.target.value)} placeholder="例如：完成接口开发与单元测试" />
        </label>
        <label>
          剩余工作
          <textarea value={form.remainingWork} onChange={(e) => set('remainingWork', e.target.value)} style={{ minHeight: 56 }} />
        </label>
        <div className="tm-form-grid">
          <label>
            当前问题
            <textarea value={form.issues} onChange={(e) => set('issues', e.target.value)} style={{ minHeight: 56 }} />
          </label>
          <label>
            风险
            <textarea value={form.risks} onChange={(e) => set('risks', e.target.value)} style={{ minHeight: 56 }} />
          </label>
          <label>
            预计完成日期
            <input type="date" value={form.estimatedCompletionAt} onChange={(e) => set('estimatedCompletionAt', e.target.value)} />
          </label>
        </div>
        <Msg error={error} />
      </div>
      <Actions>
        <Button variant="secondary" onClick={onClose}>
          取消
        </Button>
        <Button onClick={submit} disabled={busy}>
          保存进度
        </Button>
      </Actions>
    </Modal>
  );
}

function ReasonModal({ title, hint, confirmLabel, danger, onClose, onSubmit }) {
  const [reason, setReason] = useState('');
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const submit = async () => {
    if (!reason.trim()) {
      setError('请填写原因');
      return;
    }
    setBusy(true);
    setError('');
    try {
      await onSubmit(reason.trim());
      onClose();
    } catch (e) {
      setError(e.message);
      setBusy(false);
    }
  };
  return (
    <Modal title={title} onClose={onClose} width={440}>
      <div className="tm-form-fields">
        {hint && <p className="modal-text">{hint}</p>}
        <label>
          原因 *
          <textarea value={reason} onChange={(e) => setReason(e.target.value)} placeholder="请说明原因" />
        </label>
        <Msg error={error} />
      </div>
      <Actions>
        <Button variant="secondary" onClick={onClose}>
          取消
        </Button>
        <Button variant={danger ? 'danger' : 'primary'} onClick={submit} disabled={busy}>
          {confirmLabel}
        </Button>
      </Actions>
    </Modal>
  );
}

function SubmitReviewModal({ task, artifacts, onClose, onDone }) {
  const [form, set] = useModalForm({ deliveryNote: '', deliverables: '', artifactIds: [] }, true);
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const active = (artifacts || []).filter((a) => a.status !== 'removed');
  const toggle = (id) => set('artifactIds', form.artifactIds.includes(id) ? form.artifactIds.filter((x) => x !== id) : [...form.artifactIds, id]);
  const submit = async () => {
    setError('');
    if (!form.deliveryNote.trim()) {
      setError('请填写交付说明');
      return;
    }
    setBusy(true);
    try {
      const deliverables = form.deliverables
        .split('\n')
        .map((s) => s.trim())
        .filter(Boolean);
      await api('tasks.submitReview', {
        id: task.id,
        deliveryNote: form.deliveryNote.trim(),
        deliverables,
        artifactIds: form.artifactIds,
      });
      onDone();
    } catch (e) {
      setError(e.message);
      setBusy(false);
    }
  };
  return (
    <Modal title="提交验收" onClose={onClose} width={560}>
      <div className="tm-form-fields">
        <label>
          交付说明 *
          <textarea
            value={form.deliveryNote}
            onChange={(e) => set('deliveryNote', e.target.value)}
            placeholder="描述本次交付的内容、实现方式、验证情况等"
          />
        </label>
        <label>
          交付物清单（每行一项，可选）
          <textarea
            value={form.deliverables}
            onChange={(e) => set('deliverables', e.target.value)}
            placeholder={'例如：\n接口文档 docs/api.md\n单元测试 42 项全部通过'}
            style={{ minHeight: 60 }}
          />
        </label>
        {active.length > 0 && (
          <div>
            <div className="field-label" style={{ marginBottom: 6 }}>
              关联研发产物（将合并进交付物）
            </div>
            <div className="tm-check-list">
              {active.map((a) => (
                <label key={a.id} style={{ flexDirection: 'row', alignItems: 'center', gap: 5, fontWeight: 400 }}>
                  <input type="checkbox" checked={form.artifactIds.includes(a.id)} onChange={() => toggle(a.id)} />
                  {artifactTypeLabel(a.type)}：{a.name}
                </label>
              ))}
            </div>
          </div>
        )}
        <Msg error={error} />
      </div>
      <Actions>
        <Button variant="secondary" onClick={onClose}>
          取消
        </Button>
        <Button onClick={submit} disabled={busy}>
          提交验收
        </Button>
      </Actions>
    </Modal>
  );
}

function ReviewModal({ task, onClose, onDone }) {
  const pending = (task.reviews || []).find((r) => r.status === 'pending');
  const [form, set] = useModalForm({ conclusion: 'approved', comment: '', criteria: '' }, true);
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const submit = async () => {
    setError('');
    if (form.conclusion === 'rejected' && !form.comment.trim()) {
      setError('退回时必须填写验收意见');
      return;
    }
    setBusy(true);
    try {
      let criteria = null;
      try {
        criteria = parseJsonField(form.criteria, '验收标准核对结果');
      } catch (e) {
        setError(e.message);
        setBusy(false);
        return;
      }
      await api('tasks.review', {
        id: task.id,
        reviewId: pending?.id,
        conclusion: form.conclusion,
        comment: form.comment.trim(),
        criteriaResults: criteria,
      });
      onDone();
    } catch (e) {
      setError(e.message);
      setBusy(false);
    }
  };
  return (
    <Modal title={`验收第 ${pending?.round || ''} 轮交付`} onClose={onClose} width={560}>
      <div className="tm-form-fields">
        {pending && (
          <div className="tm-panel" style={{ padding: '10px 12px' }}>
            <div className="tm-item-sub" style={{ marginBottom: 4 }}>
              交付说明
            </div>
            <div className="tm-text-block">{pending.deliveryNote || '—'}</div>
          </div>
        )}
        <div>
          <div className="field-label" style={{ marginBottom: 6 }}>
            验收结论
          </div>
          <div style={{ display: 'flex', gap: 16 }}>
            <label style={{ flexDirection: 'row', alignItems: 'center', gap: 6, fontWeight: 400 }}>
              <input type="radio" name="tm-conclusion" checked={form.conclusion === 'approved'} onChange={() => set('conclusion', 'approved')} />
              通过（任务完成，进度 100%）
            </label>
            <label style={{ flexDirection: 'row', alignItems: 'center', gap: 6, fontWeight: 400 }}>
              <input type="radio" name="tm-conclusion" checked={form.conclusion === 'rejected'} onChange={() => set('conclusion', 'rejected')} />
              退回（回到进行中）
            </label>
          </div>
        </div>
        <label>
          验收意见{form.conclusion === 'rejected' ? ' *' : ''}
          <textarea value={form.comment} onChange={(e) => set('comment', e.target.value)} placeholder={form.conclusion === 'rejected' ? '请说明退回原因与修改要求' : '可选'} />
        </label>
        <label>
          验收标准核对结果（JSON，可选）
          <textarea
            value={form.criteria}
            onChange={(e) => set('criteria', e.target.value)}
            placeholder='例如：{"接口可用": true, "测试通过": true, "备注": "..."}'
            style={{ minHeight: 56, fontFamily: 'var(--mono)', fontSize: 12 }}
          />
        </label>
        <Msg error={error} />
      </div>
      <Actions>
        <Button variant="secondary" onClick={onClose}>
          取消
        </Button>
        <Button variant={form.conclusion === 'rejected' ? 'danger' : 'primary'} onClick={submit} disabled={busy}>
          {form.conclusion === 'rejected' ? '退回任务' : '通过验收'}
        </Button>
      </Actions>
    </Modal>
  );
}

function ArtifactModal({ task, artifact, onClose, onDone }) {
  const editing = !!artifact;
  const [form, set] = useModalForm(
    {
      type: artifact?.type || 'source_code',
      name: artifact?.name || '',
      description: artifact?.description || '',
      pathOrUrl: artifact?.pathOrUrl || '',
      repository: artifact?.repository || '',
      branch: artifact?.branch || '',
      commitId: artifact?.commitId || '',
      version: artifact?.version || '',
      status: artifact?.status || 'active',
      artifactKey: '',
    },
    true
  );
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const submit = async () => {
    setError('');
    if (!form.name.trim()) {
      setError('请填写产物名称');
      return;
    }
    setBusy(true);
    try {
      const fields = {
        type: form.type,
        name: form.name.trim(),
        description: form.description,
        pathOrUrl: form.pathOrUrl.trim(),
        repository: form.repository.trim(),
        branch: form.branch.trim(),
        commitId: form.commitId.trim(),
        version: form.version.trim(),
      };
      if (editing) {
        await api('tasks.artifacts.update', { id: task.id, artifactId: artifact.id, ...fields, status: form.status });
      } else {
        await api('tasks.artifacts.add', { id: task.id, ...fields, artifactKey: form.artifactKey.trim() || undefined });
      }
      onDone();
    } catch (e) {
      setError(e.message);
      setBusy(false);
    }
  };
  return (
    <Modal title={editing ? '编辑研发产物' : '新增研发产物'} onClose={onClose} width={560}>
      <div className="tm-form-fields">
        <div className="tm-form-grid">
          <label>
            产物类型 *
            <select value={form.type} onChange={(e) => set('type', e.target.value)}>
              {ARTIFACT_TYPES.map((t) => (
                <option key={t.value} value={t.value}>
                  {t.label}
                </option>
              ))}
            </select>
          </label>
          <label>
            产物名称 *
            <input value={form.name} onChange={(e) => set('name', e.target.value)} placeholder="如：任务模块接口文档" />
          </label>
        </div>
        <label>
          文件路径或链接
          <input value={form.pathOrUrl} onChange={(e) => set('pathOrUrl', e.target.value)} placeholder="如 docs/task-api.md 或 https://..." />
        </label>
        <label>
          说明
          <textarea value={form.description} onChange={(e) => set('description', e.target.value)} style={{ minHeight: 60 }} />
        </label>
        <div className="tm-form-grid">
          <label>
            代码仓库
            <input value={form.repository} onChange={(e) => set('repository', e.target.value)} />
          </label>
          <label>
            分支
            <input value={form.branch} onChange={(e) => set('branch', e.target.value)} />
          </label>
          <label>
            提交 ID
            <input value={form.commitId} onChange={(e) => set('commitId', e.target.value)} />
          </label>
          <label>
            版本
            <input value={form.version} onChange={(e) => set('version', e.target.value)} />
          </label>
          {editing ? (
            <label>
              状态
              <select value={form.status} onChange={(e) => set('status', e.target.value)}>
                <option value="active">有效</option>
                <option value="deprecated">已废弃</option>
              </select>
            </label>
          ) : (
            <label>
              去重标识 artifactKey（可选）
              <input value={form.artifactKey} onChange={(e) => set('artifactKey', e.target.value)} placeholder="相同 key 重复添加会更新同一产物" />
            </label>
          )}
        </div>
        <Msg error={error} />
      </div>
      <Actions>
        <Button variant="secondary" onClick={onClose}>
          取消
        </Button>
        <Button onClick={submit} disabled={busy}>
          {editing ? '保存' : '添加'}
        </Button>
      </Actions>
    </Modal>
  );
}

function DecomposeModal({ task, members, onClose, onDone }) {
  const empty = () => ({ title: '', type: 'feature', priority: 'medium', assigneeId: '', reviewerId: '', plannedEndAt: '' });
  const [rows, setRows] = useState([empty()]);
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const patch = (i, key, value) => setRows((rs) => rs.map((r, idx) => (idx === i ? { ...r, [key]: value } : r)));
  const submit = async () => {
    setError('');
    const subtasks = rows
      .filter((r) => r.title.trim())
      .map((r) => ({
        title: r.title.trim(),
        type: r.type,
        priority: r.priority,
        assigneeId: r.assigneeId || undefined,
        reviewerId: r.reviewerId || undefined,
        plannedEndAt: r.plannedEndAt || undefined,
      }));
    if (!subtasks.length) {
      setError('请至少填写一个子任务标题');
      return;
    }
    setBusy(true);
    try {
      await api('tasks.decompose', { id: task.id, subtasks });
      onDone();
    } catch (e) {
      setError(e.message);
      setBusy(false);
    }
  };
  return (
    <Modal title={`拆解子任务（父任务 ${task.taskNo}）`} onClose={onClose} width={720}>
      <div className="tm-form-fields">
        {rows.map((r, i) => (
          <div key={i} className="tm-panel" style={{ padding: 10 }}>
            <div className="tm-form-grid">
              <label className="span-2" style={{ gridColumn: '1 / -1' }}>
                子任务标题 *
                <input value={r.title} onChange={(e) => patch(i, 'title', e.target.value)} placeholder="子任务标题" />
              </label>
              <label>
                类型
                <select value={r.type} onChange={(e) => patch(i, 'type', e.target.value)}>
                  {TYPES.map((t) => (
                    <option key={t.value} value={t.value}>
                      {t.label}
                    </option>
                  ))}
                </select>
              </label>
              <label>
                优先级
                <select value={r.priority} onChange={(e) => patch(i, 'priority', e.target.value)}>
                  {PRIORITIES.map((p) => (
                    <option key={p.value} value={p.value}>
                      {p.label}
                    </option>
                  ))}
                </select>
              </label>
              <label>
                负责人
                <MemberSelect value={r.assigneeId} onChange={(v) => patch(i, 'assigneeId', v || '')} members={members} placeholder="未分配" />
              </label>
              <label>
                验收人
                <MemberSelect
                  value={r.reviewerId}
                  onChange={(v) => patch(i, 'reviewerId', v || '')}
                  members={members}
                  placeholder="未指定"
                  exclude={r.assigneeId ? [r.assigneeId] : []}
                />
              </label>
              <label>
                计划完成日期
                <input type="date" value={r.plannedEndAt} onChange={(e) => patch(i, 'plannedEndAt', e.target.value)} />
              </label>
            </div>
            {rows.length > 1 && (
              <div style={{ display: 'flex', justifyContent: 'flex-end', marginTop: 6 }}>
                <Button variant="secondary" small icon={<Trash2 size={13} />} onClick={() => setRows((rs) => rs.filter((_, idx) => idx !== i))}>
                  移除
                </Button>
              </div>
            )}
          </div>
        ))}
        <div>
          <Button variant="secondary" small icon={<Plus size={13} />} onClick={() => setRows((rs) => [...rs, empty()])}>
            再添加一个子任务
          </Button>
        </div>
        <Msg error={error} />
      </div>
      <Actions>
        <Button variant="secondary" onClick={onClose}>
          取消
        </Button>
        <Button onClick={submit} disabled={busy}>
          创建子任务
        </Button>
      </Actions>
    </Modal>
  );
}

// ---------------------------------------------------------------------------
// detail view
// ---------------------------------------------------------------------------

export function TaskDetailView({ id, onChanged, embedded }) {
  const navigate = useNavigate();
  const toast = useToast();
  const { user, canWrite } = useApp();
  const members = useMembers();
  const [data, setData] = useState(null);
  const [error, setError] = useState(null);
  const [modal, setModal] = useState(null);
  const [artifactType, setArtifactType] = useState('');
  const [timelineFilter, setTimelineFilter] = useState('');
  const [comment, setComment] = useState('');
  const [depInput, setDepInput] = useState('');
  const [busy, setBusy] = useState(false);

  const load = useCallback(
    async (silent = false) => {
      try {
        const d = await api('tasks.get', { id });
        setData(d);
        setError(null);
      } catch (e) {
        if (!silent) setError(e);
      }
    },
    [id]
  );

  useEffect(() => {
    setData(null);
    setError(null);
    setModal(null);
    load();
  }, [load]);

  const refresh = useCallback(async () => {
    await load(true);
    onChanged?.();
  }, [load, onChanged]);

  const toastErr = (e) => toast(e.message, 'error');

  const act = async (method, body, okMsg) => {
    try {
      await api(method, body);
      if (okMsg) toast(okMsg);
      await refresh();
    } catch (e) {
      toastErr(e);
    }
  };

  const archiveToggle = async () => {
    try {
      await api('tasks.archive', { id: data.id, archived: !data.archivedAt });
      toast(data.archivedAt ? '已取消归档' : '任务已归档');
      await refresh();
    } catch (e) {
      toastErr(e);
    }
  };

  const addDependency = async () => {
    if (!depInput.trim()) return;
    setBusy(true);
    try {
      await api('tasks.addDependency', { id: data.id, dependsOn: depInput.trim() });
      setDepInput('');
      toast('已添加前置依赖');
      await refresh();
    } catch (e) {
      toastErr(e);
    } finally {
      setBusy(false);
    }
  };

  const submitComment = async () => {
    if (!comment.trim()) return;
    setBusy(true);
    try {
      await api('tasks.comment', { id: data.id, content: comment.trim() });
      setComment('');
      await refresh();
    } catch (e) {
      toastErr(e);
    } finally {
      setBusy(false);
    }
  };

  if (error) {
    return (
      <Empty>
        <p>{error.message}</p>
        <Button variant="secondary" small onClick={() => navigate('/tasks/all')}>
          返回任务列表
        </Button>
      </Empty>
    );
  }
  if (!data) {
    return (
      <div style={{ padding: '40px 0', display: 'flex', justifyContent: 'center' }}>
        <Spinner />
      </div>
    );
  }

  const p = data.permissions || {};
  const archived = !!data.archivedAt;
  const status = data.status;
  const mine = (list) => (list || []).some((x) => x.id === user?.id);
  const isCollab = mine(data.collaborators);
  const isParticipant = mine(data.participants);
  const canArtifacts = canWrite && !archived && (p.canEdit || isCollab || isParticipant);
  const artifacts = data.artifacts || [];
  const visibleArtifacts = artifactType ? artifacts.filter((a) => a.type === artifactType) : artifacts;
  const timeline = data.timeline || [];
  const timelineActions = Array.from(new Set(timeline.map((a) => a.action)));
  const visibleTimeline = timelineFilter ? timeline.filter((a) => a.action === timelineFilter) : timeline;
  const activeArtifacts = artifacts.filter((a) => a.status !== 'removed');
  const closeModal = () => setModal(null);
  const doneModal = async () => {
    setModal(null);
    await refresh();
  };
  const transition = async (action) => {
    try {
      await api('tasks.transition', { id: data.id, action });
      toast('任务状态已更新');
      await refresh();
    } catch (e) {
      toastErr(e);
    }
  };

  return (
    <div className="tm-detail">
      <div className="tm-detail-head">
        <div style={{ minWidth: 0 }}>
          <div style={{ display: 'flex', flexWrap: 'wrap', alignItems: 'center', gap: 8, marginBottom: 6 }}>
            <Link to="/tasks/all" className="tm-meta" style={{ textDecoration: 'none' }}>
              ← 任务列表
            </Link>
            <span className="tm-no">{data.taskNo}</span>
            <StatusBadge status={status} />
            <PriorityBadge priority={data.priority} />
            <TypeBadge type={data.type} />
            {archived && <span className="tm-tag danger">已归档</span>}
            {data.overdue && <span className="tm-tag danger">已逾期</span>}
            {data.parentId && (
              <Link className="tm-tag accent" to={`/tasks/${data.parentId}`}>
                父任务 {data.parentTaskNo}
              </Link>
            )}
          </div>
          <h1 className="tm-detail-title">{data.title}</h1>
          <div className="tm-meta">
            项目：{data.projectName}（{data.projectKey}） · 创建人：{data.createdByName || '—'} · 创建于 {fmtTime(data.createdAt)} · 更新于 {fmtTime(data.updatedAt)}
          </div>
          {data.statusReason && <div className="tm-meta" style={{ marginTop: 4 }}>状态说明：{data.statusReason}</div>}
        </div>
        <div className="tm-detail-actions">
          {p.canEdit && !archived && (
            <Button variant="secondary" small onClick={() => navigate(`/tasks/${data.id}/edit`)}>
              编辑
            </Button>
          )}
          {p.canAssign && !archived && (
            <Button variant="secondary" small onClick={() => setModal({ type: 'assign' })}>
              分配 / 协作
            </Button>
          )}
          {p.canTransition && !archived && status === 'pending' && (
            <Button small onClick={() => transition('start')}>
              开始任务
            </Button>
          )}
          {p.canTransition && !archived && status === 'in_progress' && (
            <Button variant="secondary" small onClick={() => setModal({ type: 'pause' })}>
              暂停
            </Button>
          )}
          {p.canTransition && !archived && status === 'paused' && (
            <Button small onClick={() => transition('resume')}>
              恢复任务
            </Button>
          )}
          {p.canProgress && !archived && status === 'in_progress' && (
            <Button variant="secondary" small onClick={() => setModal({ type: 'progress' })}>
              更新进度
            </Button>
          )}
          {p.canSubmitReview && !archived && status === 'in_progress' && (
            <Button small onClick={() => setModal({ type: 'submit' })}>
              提交验收
            </Button>
          )}
          {p.canReview && !archived && status === 'pending_review' && (
            <Button small onClick={() => setModal({ type: 'review' })}>
              验收
            </Button>
          )}
          {p.canTransition && !archived && ['unassigned', 'pending', 'in_progress', 'paused'].includes(status) && (
            <Button variant="secondary" small onClick={() => setModal({ type: 'cancel' })}>
              取消任务
            </Button>
          )}
          {p.canArchive && (
            <Button variant="secondary" small onClick={archiveToggle}>
              {archived ? '取消归档' : '归档'}
            </Button>
          )}
          {p.canDelete && (
            <Button variant="danger" small icon={<Trash2 size={13} />} onClick={() => setModal({ type: 'delete' })}>
              删除
            </Button>
          )}
        </div>
      </div>

      <div className="tm-info-grid" style={{ marginTop: 16 }}>
        <div className="tm-info-item">
          <span className="tm-info-label">负责人</span>
          <span className="tm-info-value">{data.assigneeName || <span className="muted">未分配</span>}</span>
        </div>
        <div className="tm-info-item">
          <span className="tm-info-label">验收人</span>
          <span className="tm-info-value">{data.reviewerName || <span className="muted">未指定</span>}</span>
        </div>
        <div className="tm-info-item">
          <span className="tm-info-label">任务进度</span>
          <span className="tm-info-value" style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
            <ProgressBar value={data.progress} />
            <span style={{ whiteSpace: 'nowrap' }}>{data.progress}%</span>
          </span>
        </div>
        <div className="tm-info-item">
          <span className="tm-info-label">计划开始</span>
          <span className="tm-info-value">{fmtDay(data.plannedStartAt)}</span>
        </div>
        <div className="tm-info-item">
          <span className="tm-info-label">计划完成</span>
          <span className={`tm-info-value ${data.overdue ? 'tm-overdue' : ''}`}>{fmtDay(data.plannedEndAt)}</span>
        </div>
        <div className="tm-info-item">
          <span className="tm-info-label">实际完成</span>
          <span className="tm-info-value">{fmtTime(data.actualCompletedAt)}</span>
        </div>
        <div className="tm-info-item">
          <span className="tm-info-label">外部编号</span>
          <span className="tm-info-value">{data.externalNo || '—'}</span>
        </div>
        <div className="tm-info-item">
          <span className="tm-info-label">项目负责人</span>
          <span className="tm-info-value">{data.project?.ownerId ? members.find((m) => m.id === data.project.ownerId)?.name || '—' : '—'}</span>
        </div>
      </div>

      {(data.description || data.businessRules || data.acceptanceCriteria || data.deliveryRequirements) && (
        <div className="tm-panel" style={{ marginTop: 16 }}>
          {data.description && (
            <div style={{ marginBottom: 12 }}>
              <div className="tm-info-label" style={{ marginBottom: 4 }}>任务描述</div>
              <div className="tm-text-block">{data.description}</div>
            </div>
          )}
          {data.businessRules && (
            <div style={{ marginBottom: 12 }}>
              <div className="tm-info-label" style={{ marginBottom: 4 }}>业务规则</div>
              <div className="tm-text-block">{data.businessRules}</div>
            </div>
          )}
          {data.acceptanceCriteria && (
            <div style={{ marginBottom: 12 }}>
              <div className="tm-info-label" style={{ marginBottom: 4 }}>验收标准</div>
              <div className="tm-text-block">{data.acceptanceCriteria}</div>
            </div>
          )}
          {data.deliveryRequirements && (
            <div>
              <div className="tm-info-label" style={{ marginBottom: 4 }}>交付要求</div>
              <div className="tm-text-block">{data.deliveryRequirements}</div>
            </div>
          )}
        </div>
      )}

      {/* ---- subtasks ---- */}
      <div className="tm-section-title">
        <span>子任务（{(data.subtasks || []).length}）</span>
        {p.canAssign && !archived && !['completed', 'cancelled'].includes(status) && (
          <Button variant="secondary" small icon={<Plus size={13} />} onClick={() => setModal({ type: 'decompose' })}>
            拆解子任务
          </Button>
        )}
      </div>
      {(data.subtasks || []).length === 0 ? (
        <div className="tm-meta">暂无子任务</div>
      ) : (
        <div className="tm-panel" style={{ padding: '4px 10px' }}>
          {data.subtasks.map((s) => (
            <Link key={s.id} to={`/tasks/${s.id}`} className="tm-mini-row">
              <span className="tm-mini-no">{s.taskNo}</span>
              <StatusBadge status={s.status} />
              <PriorityBadge priority={s.priority} />
              <span className="tm-mini-title">{s.title}</span>
              <span className="tm-meta">{s.progress}%</span>
              <span className="tm-meta">{s.assigneeName || '未分配'}</span>
              <span className={`tm-meta ${s.overdue ? 'tm-overdue' : ''}`}>{fmtDay(s.plannedEndAt)}</span>
            </Link>
          ))}
        </div>
      )}

      {/* ---- dependencies ---- */}
      <div className="tm-section-title">
        <span>任务依赖</span>
      </div>
      <div className="tm-panel">
        <div className="tm-info-label" style={{ marginBottom: 6 }}>前置依赖（需先完成才能开始/恢复本任务）</div>
        <div className="tm-chip-list" style={{ marginBottom: 8 }}>
          {(data.dependencies || []).length === 0 && <span className="tm-meta">无</span>}
          {(data.dependencies || []).map((d) => (
            <span key={d.id} className="tm-chip">
              <Link to={`/tasks/${d.id}`} style={{ color: 'inherit', textDecoration: 'none' }}>
                {d.taskNo} {d.title}
              </Link>
              <StatusBadge status={d.status} />
              {p.canEdit && !archived && (
                <button
                  title="移除依赖"
                  onClick={() => act('tasks.removeDependency', { id: data.id, dependsOn: d.id }, '已移除依赖')}
                  type="button"
                >
                  ×
                </button>
              )}
            </span>
          ))}
        </div>
        {p.canEdit && !archived && (
          <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap', alignItems: 'center' }}>
            <input
              value={depInput}
              onChange={(e) => setDepInput(e.target.value)}
              placeholder="输入前置任务的编号或 ID，例如 TASK-0002"
              style={{ maxWidth: 280, fontSize: 13, padding: '6px 8px' }}
              onKeyDown={(e) => e.key === 'Enter' && addDependency()}
            />
            <Button variant="secondary" small onClick={addDependency} disabled={busy || !depInput.trim()}>
              添加依赖
            </Button>
          </div>
        )}
        <div className="tm-info-label" style={{ margin: '12px 0 6px' }}>被依赖任务（本任务完成后才能开始）</div>
        <div className="tm-chip-list">
          {(data.dependents || []).length === 0 && <span className="tm-meta">无</span>}
          {(data.dependents || []).map((d) => (
            <Link key={d.id} to={`/tasks/${d.id}`} className="tm-chip">
              {d.taskNo} {d.title}
              <StatusBadge status={d.status} />
            </Link>
          ))}
        </div>
      </div>

      {/* ---- people & sessions ---- */}
      <div className="tm-section-title">
        <span>协作与研发参与</span>
      </div>
      <div className="tm-grid-3">
        <div className="tm-panel">
          <div className="tm-panel-title">
            协作人 <span className="tm-count">{(data.collaborators || []).length}</span>
          </div>
          <div className="tm-chip-list">
            {(data.collaborators || []).length === 0 && <span className="tm-meta">暂无协作人</span>}
            {(data.collaborators || []).map((c) => (
              <span key={c.id} className="tm-chip" title={c.email}>
                {c.name}
              </span>
            ))}
          </div>
        </div>
        <div className="tm-panel">
          <div className="tm-panel-title">
            研发参与人 <span className="tm-count">{(data.participants || []).length}</span>
          </div>
          {(data.participants || []).length === 0 && <span className="tm-meta">暂无（AI 同步进展时会自动登记）</span>}
          {(data.participants || []).map((pt) => (
            <div key={pt.id} style={{ marginBottom: 8 }}>
              <div className="tm-item-title" style={{ fontSize: 13 }}>{pt.name}</div>
              <div className="tm-item-sub">
                首次加入 {fmtTime(pt.firstJoinedAt)} · 最近参与 {fmtTime(pt.lastJoinedAt)}
              </div>
              {(pt.sessionRefs || []).length > 0 && (
                <div className="tm-chip-list" style={{ marginTop: 4 }}>
                  {pt.sessionRefs.map((s, i) => (
                    <span key={i} className="tm-tag mono">
                      会话 {s}
                    </span>
                  ))}
                </div>
              )}
            </div>
          ))}
        </div>
        <div className="tm-panel">
          <div className="tm-panel-title">
            AI 会话 <span className="tm-count">{(data.sessions || []).length}</span>
          </div>
          {(data.sessions || []).length === 0 && <span className="tm-meta">暂无 AI 会话记录</span>}
          {(data.sessions || []).map((s) => (
            <div key={s.id} style={{ marginBottom: 8, fontSize: 12 }}>
              <div style={{ fontWeight: 600 }}>
                {s.toolName || 'AI 工具'} <span className="tm-tag">{s.status}</span>
              </div>
              <div className="tm-item-sub mono">会话 {s.sessionId}</div>
              <div className="tm-item-sub">
                {s.userName}
                {s.repository ? ` · ${s.repository}` : ''}
                {s.branch ? `@${s.branch}` : ''} · 最近活跃 {fmtTime(s.lastActiveAt)}
              </div>
            </div>
          ))}
        </div>
      </div>

      {/* ---- artifacts ---- */}
      <div className="tm-section-title">
        <span>研发产物（{visibleArtifacts.length}）</span>
        <span style={{ display: 'flex', gap: 8, alignItems: 'center' }}>
          <select
            value={artifactType}
            onChange={(e) => setArtifactType(e.target.value)}
            style={{ fontSize: 12, padding: '4px 6px' }}
            aria-label="按产物类型过滤"
          >
            <option value="">全部类型</option>
            {ARTIFACT_TYPES.map((t) => (
              <option key={t.value} value={t.value}>
                {t.label}
              </option>
            ))}
          </select>
          {canArtifacts && (
            <Button variant="secondary" small icon={<Plus size={13} />} onClick={() => setModal({ type: 'artifact', artifact: null })}>
              新增产物
            </Button>
          )}
        </span>
      </div>
      {visibleArtifacts.length === 0 ? (
        <div className="tm-meta">暂无研发产物。AI Agent 可通过 task_sync_development 自动登记代码提交、测试报告等产物，也可手动新增。</div>
      ) : (
        visibleArtifacts.map((a) => {
          const st = ARTIFACT_STATUS_MAP[a.status] || { label: a.status, color: '#8796a5' };
          const link = a.pathOrUrl && /^https?:\/\//i.test(a.pathOrUrl);
          return (
            <div key={a.id} className="tm-item-card">
              <div className="tm-item-head">
                <span className="tm-item-title">
                  <span className="tm-tag accent" style={{ marginRight: 6 }}>
                    {artifactTypeLabel(a.type)}
                  </span>
                  {link ? (
                    <a href={a.pathOrUrl} target="_blank" rel="noreferrer">
                      {a.name}
                    </a>
                  ) : (
                    a.name
                  )}
                </span>
                <span style={{ display: 'flex', gap: 6, alignItems: 'center' }}>
                  <Badge label={st.label} color={st.color} />
                  {canArtifacts && a.status !== 'removed' && (
                    <>
                      <Button variant="secondary" small onClick={() => setModal({ type: 'artifact', artifact: a })}>
                        编辑
                      </Button>
                      <Button variant="secondary" small onClick={() => act('tasks.artifacts.remove', { id: data.id, artifactId: a.id }, '已移除产物')}>
                        移除
                      </Button>
                    </>
                  )}
                </span>
              </div>
              {a.description && <div className="tm-item-body">{a.description}</div>}
              <dl className="tm-kv">
                {a.pathOrUrl && (
                  <>
                    <dt>路径/链接</dt>
                    <dd className="mono">{a.pathOrUrl}</dd>
                  </>
                )}
                {(a.repository || a.branch || a.commitId) && (
                  <>
                    <dt>代码提交</dt>
                    <dd className="mono">
                      {[a.repository, a.branch, a.commitId].filter(Boolean).join(' / ')}
                    </dd>
                  </>
                )}
                {a.version && (
                  <>
                    <dt>版本</dt>
                    <dd>{a.version}</dd>
                  </>
                )}
                <dt>登记信息</dt>
                <dd>
                  {a.createdByName || '—'} · {fmtTime(a.createdAt)}
                  {a.lastSyncedAt ? ` · 最近同步 ${fmtTime(a.lastSyncedAt)}` : ''}
                  {a.toolName ? ` · 来源 ${a.toolName}` : ''}
                  {a.aiSessionId ? ` · 会话 ${a.aiSessionId}` : ''}
                </dd>
              </dl>
            </div>
          );
        })
      )}

      {/* ---- progress records ---- */}
      <div className="tm-section-title">
        <span>进度记录（{(data.progressRecords || []).length}）</span>
        {p.canProgress && !archived && status === 'in_progress' && (
          <Button variant="secondary" small onClick={() => setModal({ type: 'progress' })}>
            记录进度
          </Button>
        )}
      </div>
      {(data.progressRecords || []).length === 0 ? (
        <div className="tm-meta">暂无进度记录</div>
      ) : (
        (data.progressRecords || []).map((r) => (
          <div key={r.id} className="tm-item-card">
            <div className="tm-item-head">
              <span className="tm-item-title">
                进度 {r.progress}% <span className="tm-item-sub">· {r.reportedByName || '—'}</span>
              </span>
              <span className="tm-item-sub">
                {fmtTime(r.createdAt)}
                {r.sessionId ? ` · 会话 ${r.sessionId}` : ''}
              </span>
            </div>
            <div className="tm-item-body">{r.completedWork}</div>
            <dl className="tm-kv">
              {r.remainingWork && (
                <>
                  <dt>剩余工作</dt>
                  <dd>{r.remainingWork}</dd>
                </>
              )}
              {r.issues && (
                <>
                  <dt>当前问题</dt>
                  <dd>{r.issues}</dd>
                </>
              )}
              {r.risks && (
                <>
                  <dt>风险</dt>
                  <dd>{r.risks}</dd>
                </>
              )}
              {r.estimatedCompletionAt && (
                <>
                  <dt>预计完成</dt>
                  <dd>{fmtDay(r.estimatedCompletionAt)}</dd>
                </>
              )}
            </dl>
          </div>
        ))
      )}

      {/* ---- reviews ---- */}
      <div className="tm-section-title">
        <span>交付验收（{(data.reviews || []).length}）</span>
        {p.canSubmitReview && !archived && status === 'in_progress' && (
          <Button variant="secondary" small onClick={() => setModal({ type: 'submit' })}>
            提交验收
          </Button>
        )}
      </div>
      {(data.reviews || []).length === 0 ? (
        <div className="tm-meta">暂无验收记录</div>
      ) : (
        (data.reviews || []).map((r) => {
          const map = {
            pending: { label: '待验收', color: '#0891b2' },
            approved: { label: '验收通过', color: '#16a34a' },
            rejected: { label: '已退回', color: '#ed2651' },
          };
          const m = map[r.status] || { label: r.status, color: '#8796a5' };
          return (
            <div key={r.id} className="tm-item-card">
              <div className="tm-item-head">
                <span className="tm-item-title">
                  第 {r.round} 轮交付 <Badge label={m.label} color={m.color} />
                </span>
                <span className="tm-item-sub">
                  {r.submitterName || '—'} 提交于 {fmtTime(r.submittedAt)}
                </span>
              </div>
              <div className="tm-item-body">{r.deliveryNote || '（无交付说明）'}</div>
              {Array.isArray(r.deliverables) && r.deliverables.length > 0 && (
                <div style={{ marginTop: 6 }}>
                  <div className="tm-info-label">交付物</div>
                  <ul style={{ margin: '4px 0 0', paddingLeft: 18, fontSize: 13 }}>
                    {r.deliverables.map((d, i) => (
                      <li key={i}>{typeof d === 'string' ? d : d?.name || d?.title || JSON.stringify(d)}</li>
                    ))}
                  </ul>
                </div>
              )}
              {(r.conclusion || r.comment || r.reviewedAt) && (
                <dl className="tm-kv">
                  <dt>验收结果</dt>
                  <dd>
                    {r.conclusion === 'approved' ? '通过' : r.conclusion === 'rejected' ? '退回' : '—'}
                    {r.reviewerName ? ` · 验收人 ${r.reviewerName}` : ''}
                    {r.reviewedAt ? ` · ${fmtTime(r.reviewedAt)}` : ''}
                  </dd>
                  {r.comment && (
                    <>
                      <dt>验收意见</dt>
                      <dd>{r.comment}</dd>
                    </>
                  )}
                </dl>
              )}
              {r.criteriaResults && (
                <pre className="tm-pre" style={{ marginTop: 6, maxHeight: 160 }}>
                  {JSON.stringify(r.criteriaResults, null, 2)}
                </pre>
              )}
            </div>
          );
        })
      )}

      {/* ---- timeline ---- */}
      <div className="tm-section-title">
        <span>操作时间线（{visibleTimeline.length}）</span>
        <select
          value={timelineFilter}
          onChange={(e) => setTimelineFilter(e.target.value)}
          style={{ fontSize: 12, padding: '4px 6px' }}
          aria-label="按操作类型过滤"
        >
          <option value="">全部操作</option>
          {timelineActions.map((a) => (
            <option key={a} value={a}>
              {activityLabel(a)}
            </option>
          ))}
        </select>
      </div>
      <div className="tm-panel">
        {visibleTimeline.length === 0 ? (
          <div className="tm-meta">暂无操作记录</div>
        ) : (
          <div className="tm-timeline">
            {visibleTimeline.map((a) => {
              const showContent =
                a.content && ['comment', 'progress_updated', 'sync'].includes(a.action) && a.content !== a.summary;
              return (
                <div key={a.id} className={`tm-timeline-item ${a.actorType === 'ai' ? 'ai' : ''}`}>
                  <span className="tm-timeline-dot" />
                  <div className="tm-timeline-main">
                    <div className="tm-timeline-head">
                      <span className="tm-tag">{activityLabel(a.action)}</span>
                      <strong style={{ fontSize: 13 }}>{a.actorName || (a.actorType === 'ai' ? 'AI 助手' : '系统')}</strong>
                      {a.actorType === 'ai' && (
                        <span className="tm-tag accent">
                          AI{a.toolName ? ` · ${a.toolName}` : ''}
                        </span>
                      )}
                      {a.sessionId && <span className="tm-tag mono">{a.sessionId}</span>}
                      <span className="tm-timeline-time">{fmtTime(a.createdAt)}</span>
                    </div>
                    <div style={{ marginTop: 2 }}>{a.summary}</div>
                    {showContent && <div className="tm-timeline-content">{a.content}</div>}
                    {a.metadata?.pendingItems && (
                      <div className="tm-timeline-content">待办事项：{a.metadata.pendingItems}</div>
                    )}
                  </div>
                </div>
              );
            })}
          </div>
        )}
        {p.canComment && !archived && (
          <div className="tm-comment-box">
            <textarea
              value={comment}
              onChange={(e) => setComment(e.target.value)}
              placeholder="写评论…（支持多行，保存后展示在时间线中）"
            />
            <div style={{ display: 'flex', justifyContent: 'flex-end' }}>
              <Button small icon={<MessageSquare size={13} />} onClick={submitComment} disabled={busy || !comment.trim()}>
                发表评论
              </Button>
            </div>
          </div>
        )}
      </div>

      {/* ---- modals ---- */}
      {modal?.type === 'assign' && <AssignModal task={data} members={members} onClose={closeModal} onDone={doneModal} />}
      {modal?.type === 'progress' && <ProgressModal task={data} onClose={closeModal} onDone={doneModal} />}
      {modal?.type === 'pause' && (
        <ReasonModal
          title="暂停任务"
          confirmLabel="暂停"
          hint="暂停后任务将不再处于进行中，可随时恢复为进行中。"
          onClose={closeModal}
          onSubmit={(reason) => api('tasks.transition', { id: data.id, action: 'pause', reason })}
        />
      )}
      {modal?.type === 'cancel' && (
        <ReasonModal
          title="取消任务"
          confirmLabel="取消任务"
          danger
          hint="取消后任务不可恢复为其他状态，请确认。"
          onClose={closeModal}
          onSubmit={(reason) => api('tasks.transition', { id: data.id, action: 'cancel', reason })}
        />
      )}
      {modal?.type === 'submit' && <SubmitReviewModal task={data} artifacts={artifacts} onClose={closeModal} onDone={doneModal} />}
      {modal?.type === 'review' && <ReviewModal task={data} onClose={closeModal} onDone={doneModal} />}
      {modal?.type === 'artifact' && <ArtifactModal task={data} artifact={modal.artifact} onClose={closeModal} onDone={doneModal} />}
      {modal?.type === 'decompose' && <DecomposeModal task={data} members={members} onClose={closeModal} onDone={doneModal} />}
      {modal?.type === 'delete' && (
        <ConfirmModal
          title="删除任务"
          message={`确定删除任务 ${data.taskNo}（${data.title}）吗？删除后将不在列表中显示；存在子任务时无法删除。`}
          confirmLabel="删除"
          danger
          onClose={closeModal}
          onConfirm={async () => {
            try {
              await api('tasks.delete', { id: data.id });
              toast('任务已删除');
              setModal(null);
              navigate('/tasks/all');
            } catch (e) {
              toastErr(e);
              setModal(null);
            }
          }}
        />
      )}
    </div>
  );
}

export default function TaskDetailPage() {
  const { id } = useParams();
  return (
    <Scene title="研发任务" wide centered={false} headerTitle={<span className="header-title">研发任务详情</span>}>
      <TaskDetailView key={id} id={id} />
    </Scene>
  );
}
