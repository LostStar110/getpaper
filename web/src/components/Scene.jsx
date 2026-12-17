import React, { useEffect } from 'react';
import { getProductName } from '../prefs';

/** Page shell with a sticky header (title/breadcrumb on the left, actions on the right).
 *  `compact` shrinks the header bar; `fill` pins the page to the viewport height so only inner
 *  regions scroll (no page-level scrollbar); `bare` drops the header bar entirely for pages that
 *  render their own compact title row. */
export default function Scene({
  title,
  headerTitle,
  actions,
  children,
  wide,
  centered = true,
  fill = false,
  compact = false,
  bare = false,
}) {
  useEffect(() => {
    if (typeof title === 'string') document.title = `${title} - ${getProductName()}`;
  }, [title]);
  return (
    <div className={`scene ${fill ? 'scene-fill' : ''} ${compact ? 'scene-compact' : ''} ${bare ? 'scene-bare' : ''}`}>
      {!bare && (
        <header className="scene-header">
          <div className="scene-header-title">{headerTitle}</div>
          <div className="scene-header-actions">{actions}</div>
        </header>
      )}
      <div className={`scene-content ${wide ? 'wide' : ''} ${centered ? 'centered' : ''}`}>{children}</div>
    </div>
  );
}
