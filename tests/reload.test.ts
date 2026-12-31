// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import { TextSelection } from "@milkdown/kit/prose/state";
import { makeEditor } from "./editor";
import { applyDocument } from "../src/reload";

const BEFORE = "# Title\n\nFirst paragraph.\n\nSecond paragraph.\n\n- one\n- two\n\nLast paragraph.\n";

async function reloaded(before: string, after: string) {
  const editor = await makeEditor(before);
  const changed = applyDocument(editor.view, editor.parse(after));
  return { editor, changed };
}

describe("applyDocument", () => {
  it("ends up identical to loading the new file from scratch", async () => {
    const cases = [
      BEFORE.replace("Second paragraph.", "Second paragraph, rewritten by someone else."),
      BEFORE.replace("- two\n", "- two\n- three\n"),
      BEFORE.replace("First paragraph.\n\n", ""),
      "# Completely different\n\n| a | b |\n|---|---|\n| 1 | 2 |\n",
      BEFORE.replace("# Title", "## Title"),
      BEFORE + "\n<!-- @claude c1: check this -->\n\nAdded.\n\n<!-- /@claude c1 -->\n",
      "",
    ];
    for (const after of cases) {
      const { editor, changed } = await reloaded(BEFORE, after);
      const fresh = await makeEditor(after);
      expect(changed).toBe(true);
      // Two editors have separate schemas, so compare content rather than node identity.
      expect(editor.view.state.doc.toJSON()).toEqual(fresh.view.state.doc.toJSON());
      expect(editor.markdown()).toBe(fresh.markdown());
      await editor.destroy();
      await fresh.destroy();
    }
  });

  it("handles repeated text where prefix and suffix overlap", async () => {
    const before = "aaa\n\naaa\n";
    const after = "aaa\n\naaa\n\naaa\n";
    const { editor } = await reloaded(before, after);
    expect(editor.markdown()).toBe(after);
    await editor.destroy();
  });

  it("does nothing when the file is unchanged", async () => {
    const { editor, changed } = await reloaded(BEFORE, BEFORE);
    expect(changed).toBe(false);
    await editor.destroy();
  });

  it("leaves untouched blocks in the page, so nothing flashes", async () => {
    const editor = await makeEditor(BEFORE);
    const heading = editor.root.querySelector("h1");
    const first = editor.root.querySelectorAll("p")[0];
    applyDocument(editor.view, editor.parse(BEFORE.replace("Last paragraph.", "Last paragraph, edited.")));
    expect(editor.root.querySelector("h1")).toBe(heading);
    expect(editor.root.querySelectorAll("p")[0]).toBe(first);
    expect(editor.root.textContent).toContain("Last paragraph, edited.");
    await editor.destroy();
  });

  it("keeps the cursor where it was when the change is elsewhere", async () => {
    const editor = await makeEditor(BEFORE);
    const { state } = editor.view;
    let cursor = 0;
    state.doc.descendants((node, pos) => {
      if (node.isText && node.text === "First paragraph.") cursor = pos + 5;
    });
    editor.view.dispatch(state.tr.setSelection(TextSelection.create(state.doc, cursor)));
    applyDocument(editor.view, editor.parse(BEFORE.replace("Last paragraph.", "Changed.")));
    const { $from } = editor.view.state.selection;
    expect($from.parent.textContent).toBe("First paragraph.");
    expect($from.parentOffset).toBe(5);
    await editor.destroy();
  });
});
