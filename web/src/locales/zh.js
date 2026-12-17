// Chinese translations. Keys are the English strings used in the code (see src/i18n.js).
// Entries are merged from one module per area so they can be edited independently.
import common from './zh/common';
import components from './zh/components';
import document from './zh/document';
import editor from './zh/editor';
import pages from './zh/pages';
import settings from './zh/settings';

export default { ...components, ...document, ...editor, ...pages, ...settings, ...common };
