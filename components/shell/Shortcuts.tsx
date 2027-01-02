"use client";

// FE-22: the one keyboard dispatcher. A single window listener turns every key event into a shortcut id from the
// keymap in Settings (DEFAULT_SHORTCUTS plus the person's changes) and fires it as an action. It never acts while
// focus is in a field or a contenteditable, and never while a dialog is open. The `?` overlay lives here too.
import { useEffect, useRef, useState } from "react";
import { isTyping } from "@/lib/keys";
import { KEYMAP_CHANGED, actionOf, fire, getKeymap, useAction } from "./keymap";
import "./shortcutHelp.css";

/** Shortcuts that only mean something on the element that has focus (the map walk reads them itself). With nothing
 * focused (the page itself, as after a click on the WebGL canvas, which cannot take focus) `focus` fires here, so
 * Enter opens the selection's focus view on either map; arrows keep scrolling the page. */
const LOCAL = new Set(["move", "focus", "link"]);

export default function Shortcuts() {
  const [help, setHelp] = useState(false);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.defaultPrevented || e.isComposing || isTyping(e.target)) return;
      if (document.querySelector("dialog[open]")) return; // a dialog owns the keyboard; Esc closes it natively
      const hit = actionOf(e);
      const onPage = e.target === document.body || e.target === document.documentElement;
      if (!hit || (LOCAL.has(hit.id) && !(hit.id === "focus" && onPage))) return;
      e.preventDefault();
      fire(hit);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
  useAction("help", () => setHelp((h) => !h));
  return help ? <Help onClose={() => setHelp(false)} /> : null;
}

function Help({ onClose }: { onClose: () => void }) {
  const ref = useRef<HTMLDialogElement>(null);
  const [list, setList] = useState(getKeymap);
  useEffect(() => {
    const prev = document.activeElement as HTMLElement | null;
    ref.current?.showModal();
    const on = () => setList(getKeymap());
    window.addEventListener(KEYMAP_CHANGED, on);
    return () => { window.removeEventListener(KEYMAP_CHANGED, on); prev?.focus?.(); };
  }, []);
  const groups = [...new Set(list.map((s) => s.group))];
  return (
    <dialog ref={ref} className="sh-keys" aria-label="Keyboard shortcuts" onClose={onClose} onClick={(e) => e.target === ref.current && onClose()}>
      <header>
        <h2>Keyboard shortcuts</h2>
        <button type="button" onClick={onClose} aria-label="Close the shortcut list">Close</button>
      </header>
      <div className="sh-keys-grid">
        {groups.map((g) => (
          <section key={g} aria-label={g}>
            <h3>{g}</h3>
            <ul>
              {list.filter((s) => s.group === g).map((s) => (
                <li key={s.id} data-shortcut={s.id}><span>{s.what}</span><span>{s.keys.map((k, i) => <kbd key={i}>{k}</kbd>)}</span></li>
              ))}
            </ul>
          </section>
        ))}
      </div>
      <p><a href="/settings/keyboard">Change shortcuts in Settings</a></p>
    </dialog>
  );
}
