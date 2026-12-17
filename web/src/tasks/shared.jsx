import React, { useEffect, useState } from 'react';
import { Info } from 'lucide-react';
import { api } from '../api';

export const STATUSES = [
  { value: 'unassigned', label: '待分配', color: '#8796a5' },
  { value: 'pending', label: '待开始', color: '#0366d6' },
  { value: 'in_progress', label: '进行中', color: '#f08a24' },
  { value: 'paused', label: '已暂停', color: '#8b5cf6' },
  { value: 'pending_review', label: '待验收', color: '#0891b2' },
  { value: 'completed', label: '已完成', color: '#16a34a' },
  { value: 'cancelled', label: '已取消', color: '#9ca3af' },
];
export const STATUS_MAP = Object.fromEntries(STATUSES.map((s) => [s.value, s]));

export const TYPES = [
  { value: 'requirement', label: '需求' },
  { value: 'feature', label: '功能开发' },
  { value: 'bugfix', label: '缺陷修复' },
  { value: 'optimization', label: '技术优化' },
  { value: 'testing', label: '测试' },
  { value: 'other', label: '其他' },
];
export const TYPE_MAP = Object.fromEntries(TYPES.map((s) => [s.value, s]));

export const PRIORITIES = [
  { value: 'urgent', label: '紧急', color: '#ed2651' },
  { value: 'high', label: '高', color: '#f08a24' },
  { value: 'medium', label: '中', color: '#0366d6' },
  { value: 'low', label: '低', color: '#8796a5' },
];
export const PRIORITY_MAP = Object.fromEntries(PRIORITIES.map((s) => [s.value, s]));

export const ARTIFACT_TYPES = [
  { value: 'source_code', label: '源代码' },
  { value: 'code_commit', label: '代码提交' },
  { value: 'tech_doc', label: '技术文档' },
  { value: 'test_report', label: '测试报告' },
  { value: 'config_file', label: '配置文件' },
  { value: 'build_output', label: '构建产物' },
  { value: 'other', label: '其他交付文件' },
];
export const ARTIFACT_TYPE_MAP = Object.fromEntries(ARTIFACT_TYPES.map((s) => [s.value, s]));

export const ARTIFACT_STATUSES = [
  { value: 'active', label: '有效', color: '#16a34a' },
  { value: 'deprecated', label: '已废弃', color: '#f08a24' },
  { value: 'removed', label: '已移除', color: '#9ca3af' },
];
export const ARTIFACT_STATUS_MAP = Object.fromEntries(ARTIFACT_STATUSES.map((s) => [s.value, s]));

export const ACTIVITY_LABELS = {
  created: '创建任务',
  updated: '更新字段',
  assigned: '分配任务',
  assignee_changed: '变更负责人',
  reviewer_changed: '变更验收人',
  collaborators_changed: '变更协作人',
  decomposed: '拆解任务',
  status_changed: '状态流转',
  progress_updated: '更新进度',
  comment: '评论',
  review_submitted: '提交验收',
  review_approved: '验收通过',
  review_rejected: '验收退回',
  dependency_added: '添加依赖',
  dependency_removed: '移除依赖',
  archived: '归档任务',
  unarchived: '取消归档',
  deleted: '删除任务',
  artifact_added: '新增产物',
  artifact_updated: '更新产物',
  artifact_removed: '移除产物',
  participant_joined: '加入参与人',
  sync: 'AI 同步',
};

export const ACTOR_LABELS = { user: '成员', ai: 'AI', system: '系统' };

export function statusLabel(v) {
  return STATUS_MAP[v]?.label || v || '—';
}
export function typeLabel(v) {
  return TYPE_MAP[v]?.label || v || '—';
}
export function priorityLabel(v) {
  return PRIORITY_MAP[v]?.label || v || '—';
}
export function artifactTypeLabel(v) {
  return ARTIFACT_TYPE_MAP[v]?.label || '其他交付文件';
}
export function activityLabel(v) {
  return ACTIVITY_LABELS[v] || v;
}

export function Badge({ label, color = '#8796a5', title }) {
  return (
    <span className="tm-badge" title={title} style={{ color, background: `${color}1f`, borderColor: `${color}55` }}>
      {label}
    </span>
  );
}
export function StatusBadge({ status }) {
  const m = STATUS_MAP[status] || { label: status, color: '#8796a5' };
  return <Badge label={m.label} color={m.color} title={`状态：${m.label}`} />;
}
export function PriorityBadge({ priority }) {
  const m = PRIORITY_MAP[priority] || { label: priority, color: '#8796a5' };
  return <Badge label={m.label} color={m.color} title={`优先级：${m.label}`} />;
}
export function TypeBadge({ type }) {
  return <span className="tm-badge tm-badge-neutral">{typeLabel(type)}</span>;
}

export function fmtDay(v) {
  if (!v) return '—';
  return String(v).slice(0, 10);
}
export function fmtTime(v) {
  if (!v) return '—';
  const d = new Date(v);
  if (Number.isNaN(d.getTime())) return String(v);
  const pad = (n) => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

// ---- workspace members (cached per page session) ------------------------------------------
let membersPromise = null;
export function loadMembers(force = false) {
  if (!membersPromise || force) {
    membersPromise = api('users.list').catch((e) => {
      membersPromise = null;
      throw e;
    });
  }
  return membersPromise;
}
export function useMembers() {
  const [members, setMembers] = useState([]);
  useEffect(() => {
    let alive = true;
    loadMembers()
      .then((m) => {
        if (alive) setMembers(m);
      })
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, []);
  return members.filter((m) => !m.suspendedAt && !m.accountSuspendedAt);
}

/** Native select of workspace members (value = user id). */
export function MemberSelect({ value, onChange, members, placeholder = '未指定', allowEmpty = true, exclude = [], disabled, className = '' }) {
  const list = (members || []).filter((m) => !exclude.includes(m.id) || m.id === value);
  return (
    <select className={`tm-select ${className}`} value={value || ''} disabled={disabled} onChange={(e) => onChange(e.target.value || null)}>
      {allowEmpty && <option value="">{placeholder}</option>}
      {list.map((m) => (
        <option key={m.id} value={m.id}>
          {m.name}（{m.email}）
        </option>
      ))}
    </select>
  );
}

/** Keeps a controlled form value in sync with a nullable prop. */
export function useModalForm(initial, open) {
  const [form, setForm] = useState(initial);
  useEffect(() => {
    if (open) setForm(initial);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);
  const set = (key, value) => setForm((f) => ({ ...f, [key]: value }));
  return [form, set, setForm];
}

export function ProgressBar({ value = 0, color }) {
  const v = Math.max(0, Math.min(100, Number(value) || 0));
  return (
    <span className="tm-progress" title={`${v}%`}>
      <span className="tm-progress-fill" style={{ width: `${v}%`, background: color || (v >= 100 ? '#16a34a' : 'var(--accent)') }} />
    </span>
  );
}

export function StatCard({ label, value, color, onClick, hint }) {
  const Tag = onClick ? 'button' : 'div';
  return (
    <Tag className={`tm-kpi ${onClick ? 'clickable' : ''}`} onClick={onClick} type={onClick ? 'button' : undefined}>
      <span className="tm-kpi-value" style={{ color: color || 'var(--text)' }}>
        {value}
      </span>
      <span className="tm-kpi-label">{label}</span>
      {hint && <span className="tm-kpi-hint">{hint}</span>}
    </Tag>
  );
}

/** Page title whose description lives in a hover hint instead of a subtitle line. */
export function TaskTitle({ title, desc }) {
  return (
    <h1 className={`page-title tm-page-title ${desc ? 'has-hint' : ''}`} title={desc || undefined}>
      <span>{title}</span>
      {desc && (
        <span className="tm-page-hint" title={desc} aria-label={desc} role="img">
          <Info size={14} aria-hidden="true" />
        </span>
      )}
    </h1>
  );
}
