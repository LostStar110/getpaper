import React, { useEffect, useState } from 'react';
import { Link, useNavigate, useParams } from 'react-router-dom';
import { api } from '../api';
import Scene from '../components/Scene';
import { Button, Empty, Spinner } from '../components/ui';
import { useToast } from '../components/Toast';
import { useApp } from '../store';
import { PRIORITIES, TYPES, MemberSelect, TaskTitle, useMembers } from '../tasks/shared';
import '../tasks/tasks.css';

const EMPTY_FORM = {
  title: '',
  project: '',
  parentId: '',
  type: 'feature',
  priority: 'medium',
  assigneeId: '',
  reviewerId: '',
  collaborators: [],
  plannedStartAt: '',
  plannedEndAt: '',
  externalNo: '',
  description: '',
  businessRules: '',
  acceptanceCriteria: '',
  deliveryRequirements: '',
  dependsOn: '',
};

const TEXT_FIELDS = [
  ['description', '任务描述', '描述任务背景、目标与范围'],
  ['businessRules', '业务规则', '涉及的业务流程、规则约束、边界条件等'],
  ['acceptanceCriteria', '验收标准', '可逐项核对的验收条件，用于交付验收'],
  ['deliveryRequirements', '交付要求', '需要交付的代码、文档、测试报告、配置等要求'],
];

export default function TaskFormPage() {
  const { id } = useParams();
  const editing = !!id;
  const navigate = useNavigate();
  const toast = useToast();
  const { canWrite } = useApp();
  const members = useMembers();
  const [projects, setProjects] = useState([]);
  const [form, setForm] = useState(EMPTY_FORM);
  const [loaded, setLoaded] = useState(!editing);
  const [loadError, setLoadError] = useState(null);
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const [original, setOriginal] = useState(null);

  useEffect(() => {
    api('tasks.projects.list', {})
      .then(setProjects)
      .catch(() => {});
  }, []);

  useEffect(() => {
    if (!editing) {
      setForm(EMPTY_FORM);
      setLoaded(true);
      setOriginal(null);
      return;
    }
    setLoaded(false);
    api('tasks.get', { id })
      .then((d) => {
        setOriginal(d);
        setForm({
          title: d.title || '',
          project: d.projectId || '',
          parentId: d.parentTaskNo || '',
          type: d.type || 'feature',
          priority: d.priority || 'medium',
          assigneeId: d.assigneeId || '',
          reviewerId: d.reviewerId || '',
          collaborators: (d.collaborators || []).map((c) => c.id),
          plannedStartAt: d.plannedStartAt || '',
          plannedEndAt: d.plannedEndAt || '',
          externalNo: d.externalNo || '',
          description: d.description || '',
          businessRules: d.businessRules || '',
          acceptanceCriteria: d.acceptanceCriteria || '',
          deliveryRequirements: d.deliveryRequirements || '',
          dependsOn: '',
        });
        setLoaded(true);
      })
      .catch((e) => setLoadError(e));
  }, [id, editing]);

  const set = (key, value) => setForm((f) => ({ ...f, [key]: value }));
  const toggleCollab = (uid) =>
    setForm((f) => ({
      ...f,
      collaborators: f.collaborators.includes(uid) ? f.collaborators.filter((x) => x !== uid) : [...f.collaborators, uid],
    }));

  const submit = async () => {
    setError('');
    if (!form.title.trim()) {
      setError('请填写任务标题');
      return;
    }
    if (!editing && !form.project && !form.parentId.trim()) {
      setError('请选择所属项目，或填写父任务编号');
      return;
    }
    setBusy(true);
    try {
      if (editing) {
        const body = {
          id: original.id,
          title: form.title.trim(),
          type: form.type,
          description: form.description,
          businessRules: form.businessRules,
          acceptanceCriteria: form.acceptanceCriteria,
          deliveryRequirements: form.deliveryRequirements,
          priority: form.priority,
          plannedStartAt: form.plannedStartAt || '',
          plannedEndAt: form.plannedEndAt || '',
          externalNo: form.externalNo.trim(),
        };
        if ((form.reviewerId || null) !== (original.reviewerId || null)) body.reviewerId = form.reviewerId || '';
        if (form.parentId.trim() && form.parentId.trim() !== (original.parentTaskNo || '')) body.parentId = form.parentId.trim();
        // structured fields go through tasks.update; assignee / collaborators have dedicated assign semantics
        const res = await api('tasks.update', body);
        const assignBody = { id: original.id };
        let needAssign = false;
        if ((form.assigneeId || null) !== (original.assigneeId || null)) {
          assignBody.assigneeId = form.assigneeId || '';
          needAssign = true;
        }
        const oldCollab = (original.collaborators || []).map((c) => c.id).sort().join(',');
        if ([...form.collaborators].sort().join(',') !== oldCollab) {
          assignBody.collaboratorIds = form.collaborators;
          needAssign = true;
        }
        if (needAssign) await api('tasks.assign', assignBody);
        toast('任务已更新');
        navigate(`/tasks/${res?.id || original.id}`);
      } else {
        const body = {
          title: form.title.trim(),
          type: form.type,
          priority: form.priority,
          description: form.description,
          businessRules: form.businessRules,
          acceptanceCriteria: form.acceptanceCriteria,
          deliveryRequirements: form.deliveryRequirements,
        };
        if (form.parentId.trim()) body.parentId = form.parentId.trim();
        if (form.project) body.project = form.project;
        if (form.assigneeId) body.assigneeId = form.assigneeId;
        if (form.reviewerId) body.reviewerId = form.reviewerId;
        if (form.collaborators.length) body.collaboratorIds = form.collaborators;
        if (form.plannedStartAt) body.plannedStartAt = form.plannedStartAt;
        if (form.plannedEndAt) body.plannedEndAt = form.plannedEndAt;
        if (form.externalNo.trim()) body.externalNo = form.externalNo.trim();
        const deps = form.dependsOn
          .split(/[\n,，]/)
          .map((s) => s.trim())
          .filter(Boolean);
        if (deps.length) body.dependsOn = deps;
        const res = await api('tasks.create', body);
        toast('任务已创建');
        navigate(`/tasks/${res.id}`);
      }
    } catch (e) {
      setError(e.message);
      setBusy(false);
    }
  };

  if (loadError) {
    return (
      <Scene wide centered={false} title="编辑研发任务">
        <Empty>
          <p>{loadError.message}</p>
          <Button variant="secondary" small onClick={() => navigate('/tasks/all')}>
            返回任务列表
          </Button>
        </Empty>
      </Scene>
    );
  }
  if (!editing && !canWrite) {
    return (
      <Scene wide centered={false} title="新建研发任务">
        <Empty>
          <p>当前账号在当前工作区只有只读权限，无法新建任务。</p>
          <Link to="/tasks" style={{ textDecoration: 'none' }}>
            <Button variant="secondary" small>返回工作台</Button>
          </Link>
        </Empty>
      </Scene>
    );
  }
  if (!loaded) {
    return (
      <Scene wide centered={false} title="编辑研发任务">
        <div style={{ padding: '40px 0', display: 'flex', justifyContent: 'center' }}>
          <Spinner />
        </div>
      </Scene>
    );
  }
  if (editing && original && !original.permissions?.canEdit) {
    return (
      <Scene wide centered={false} title="编辑研发任务">
        <Empty>
          <p>你没有编辑该任务的权限（需要是工作区管理员、项目负责人、任务创建人或任务负责人）。</p>
          <Link to={`/tasks/${original.id}`}>
            <Button variant="secondary" small>
              返回任务详情
            </Button>
          </Link>
        </Empty>
      </Scene>
    );
  }

  return (
    <Scene
      wide
      centered={false}
      title={editing ? '编辑研发任务' : '新建研发任务'}
      headerTitle={<span className="header-title">{editing ? `编辑 ${original?.taskNo || ''}` : '新建研发任务'}</span>}
      actions={
        <Button variant="secondary" small onClick={() => navigate(editing ? `/tasks/${id}` : '/tasks/all')}>
          取消
        </Button>
      }
    >
      <TaskTitle
        title={editing ? '编辑研发任务' : '新建研发任务'}
        desc={
          editing
            ? '修改任务的结构化字段；负责人和协作人变更会通过分配操作记录到时间线'
            : '任务编号在创建时由项目自动生成；指定负责人后初始状态为“待开始”，否则为“待分配”'
        }
      />

      <div className="tm-form-section">
        <h3>基本信息</h3>
        <div className="tm-form-fields">
          <label>
            任务标题 *
            <input value={form.title} onChange={(e) => set('title', e.target.value)} placeholder="一句话描述任务目标" autoFocus />
          </label>
          <div className="tm-form-grid">
            <label>
              {editing ? '所属项目（不可修改）' : '所属项目'}
              <select value={form.project} onChange={(e) => set('project', e.target.value)} disabled={editing}>
                <option value="">{editing ? '—' : '请选择项目（或填写父任务）'}</option>
                {projects.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.key} · {p.name}
                  </option>
                ))}
              </select>
            </label>
            <label>
              父任务编号{editing ? '（填写新编号可调整父任务）' : '（可选）'}
              <input value={form.parentId} onChange={(e) => set('parentId', e.target.value)} placeholder={editing ? `当前：${original?.parentTaskNo || '无'}` : '如 TASK-0001'} />
            </label>
            <label>
              任务类型
              <select value={form.type} onChange={(e) => set('type', e.target.value)}>
                {TYPES.map((t) => (
                  <option key={t.value} value={t.value}>
                    {t.label}
                  </option>
                ))}
              </select>
            </label>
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
              负责人
              <MemberSelect value={form.assigneeId} onChange={(v) => set('assigneeId', v || '')} members={members} placeholder="暂不分配" />
            </label>
            <label>
              验收人
              <MemberSelect
                value={form.reviewerId}
                onChange={(v) => set('reviewerId', v || '')}
                members={members}
                placeholder="未指定（由管理员/项目负责人验收）"
                exclude={form.assigneeId ? [form.assigneeId] : []}
              />
            </label>
            <label>
              计划开始日期
              <input type="date" value={form.plannedStartAt} onChange={(e) => set('plannedStartAt', e.target.value)} />
            </label>
            <label>
              计划完成日期
              <input type="date" value={form.plannedEndAt} onChange={(e) => set('plannedEndAt', e.target.value)} />
            </label>
            <label>
              外部编号（如 JIRA/需求单号，工作区内唯一）
              <input value={form.externalNo} onChange={(e) => set('externalNo', e.target.value)} placeholder="可选" />
            </label>
          </div>
          <div>
            <div className="field-label" style={{ marginBottom: 6 }}>
              协作人
            </div>
            <div className="tm-check-list">
              {members.length === 0 && <span className="tm-meta">加载成员中…</span>}
              {members.map((m) => (
                <label key={m.id} style={{ flexDirection: 'row', alignItems: 'center', gap: 5, fontWeight: 400 }}>
                  <input type="checkbox" checked={form.collaborators.includes(m.id)} onChange={() => toggleCollab(m.id)} />
                  {m.name}
                </label>
              ))}
            </div>
          </div>
          {!editing && (
            <label>
              前置依赖任务（可选，多个用逗号或换行分隔，填写任务编号/ID/外部编号）
              <input value={form.dependsOn} onChange={(e) => set('dependsOn', e.target.value)} placeholder="如 TASK-0003, TASK-0004" />
            </label>
          )}
        </div>
      </div>

      <div className="tm-form-section">
        <h3>任务内容</h3>
        <div className="tm-form-fields">
          {TEXT_FIELDS.map(([key, label, placeholder]) => (
            <label key={key}>
              {label}
              <textarea value={form[key]} onChange={(e) => set(key, e.target.value)} placeholder={placeholder} style={{ minHeight: 74 }} />
            </label>
          ))}
        </div>
      </div>

      {error && (
        <div className="error-text" style={{ marginBottom: 10 }}>
          {error}
        </div>
      )}
      <div style={{ display: 'flex', gap: 8, justifyContent: 'flex-end' }}>
        <Button variant="secondary" onClick={() => navigate(editing ? `/tasks/${id}` : '/tasks/all')}>
          取消
        </Button>
        <Button onClick={submit} disabled={busy}>
          {editing ? '保存修改' : '创建任务'}
        </Button>
      </div>
    </Scene>
  );
}
