// Show a new version of the document (the file changed on disk) without rebuilding the editor:
// only the part that differs is replaced, so the page doesn't flash and the scroll position,
// cursor and undo history survive.
import type { EditorView } from "@milkdown/kit/prose/view";
import { Fragment, type Node as PMNode } from "@milkdown/kit/prose/model";

/**
 * The editor gives every heading an `id` after loading; a freshly parsed file has none. This
 * returns the document with those ids cleared (same positions), so the two can be compared.
 */
function withoutHeadingIds(node: PMNode): PMNode {
  const children: PMNode[] = [];
  node.forEach((child) => children.push(withoutHeadingIds(child)));
  const content = Fragment.fromArray(children);
  if (node.type.name === "heading" && node.attrs.id) {
    const blank = node.type.spec.attrs?.id?.default ?? "";
    return node.type.create({ ...node.attrs, id: blank }, content, node.marks);
  }
  return node.isText ? node : node.copy(content);
}

/** Makes the editor show `next` (a freshly parsed file). Returns false when it already did. */
export function applyDocument(view: EditorView, next: PMNode): boolean {
  const current = withoutHeadingIds(view.state.doc);
  const start = current.content.findDiffStart(next.content);
  if (start == null) return false;
  let { a: endCurrent, b: endNext } = current.content.findDiffEnd(next.content)!;
  // Repeated text can make the common prefix and suffix overlap; push the end past the start.
  const overlap = start - Math.min(endCurrent, endNext);
  if (overlap > 0) {
    endCurrent += overlap;
    endNext += overlap;
  }
  let tr = view.state.tr;
  try {
    tr.replace(start, endCurrent, next.slice(start, endNext));
  } catch {
    // The differing range could not be fitted in place; handled below.
  }
  if (!withoutHeadingIds(tr.doc).eq(next)) {
    tr = view.state.tr.replaceWith(0, current.content.size, next.content);
  }
  // Not an edit the user made, so Ctrl+Z should not bring the old file back.
  view.dispatch(tr.setMeta("addToHistory", false));
  return true;
}
