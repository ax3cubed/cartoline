"use client";

import { useCallback, useEffect, useMemo, useRef, useState, type KeyboardEvent as ReactKeyboardEvent } from "react";
import Link from "next/link";
import { BookOpen, ChevronDown, GitCompareArrows, Info, List, Route, Server, SquarePen, Terminal, Zap } from "lucide-react";
import { SUGGESTIONS, type Answer } from "@/lib/ask";
import { loadProviders, loadSelection, migrateOnce, saveSelection } from "@/lib/api/ai";
import { agentModels } from "@/lib/api/agent";
import type { Provider } from "@/lib/model";
import { DEFAULT_AI, loadAi, modelName, saveAi, type AiSettings } from "@/lib/ai";
import { getAskHistory } from "@/lib/source";
import { useLive, useWorkspaces, useWsRead } from "@/lib/api/live";
import type { Node as ApiNode } from "@/lib/api/types.gen";
import { AiMark } from "@/components/brand/AiMark";
import { ModelPicker, defaultModelProviders, type ModelPickerProvider, type ThinkingEffort } from "./ui/model-picker";
import History from "./ask/History";
import Composer from "./ask/Composer";
import Inspector from "./ask/Inspector";
import { TurnView, type Nav } from "./ask/Message";
import ModeSwitch, { useMoveAsk } from "./ask/ModeSwitch";
import { activeThread, askStore, focusComposer, resume, run, stop, useAsk, type Thread } from "./ask/store";
import { useAction } from "./shell/keymap";
import "./ask/ask.css";

const TIER_OF: Record<ThinkingEffort, number> = { none: 0, low: 0, medium: 1, high: 2, max: 4 };
const EFFORT_OF: ThinkingEffort[] = ["low", "medium", "high", "high", "max"];
/** The composer's id, so the sidebar and the floating panel can focus it. Only one composer is mounted at a time. */
export const ASK_INPUT_ID = "ask-input";

export interface AskProps {
  t: number;
  /** The answer whose evidence is lit on the map. */
  answer: Answer | null;
  onAnswer: (a: Answer | null) => void;
  onOpen: (id: string) => void;
  /** A citation was clicked. The host selects the node and switches to Details. Falls back to onOpen. */
  onCitation?: (id: string) => void;
  /** The selected node id. Shown as a removable @name chip and used as the subject when the question names none. */
  context?: string;
  /** A question handed over from search (`#ask=`). Fills the composer and focuses it; the person presses Enter to send. */
  initialQuestion?: string;
  /** Off the map: map URLs for a node and for an answer's evidence. Evidence then links to the map instead of lighting it. */
  hrefFor?: (id: string) => string;
  answerHref?: (turnId: string) => string;
}

type Starter = { q: string; icon: typeof Zap };
const SUGGESTION_ICONS = [Zap, Route, GitCompareArrows, BookOpen];

/** Questions about the selected node, or the general ones when nothing is selected. */
function startersFor(n: { id: string; name: string } | null): Starter[] {
  if (!n) return SUGGESTIONS.map((q, i) => ({ q, icon: SUGGESTION_ICONS[i] ?? BookOpen }));
  return [
    { q: `What does ${n.name} do?`, icon: BookOpen },
    { q: `What breaks if I change ${n.name}?`, icon: Zap },
    { q: `What changed in ${n.name} in the last 3 months?`, icon: GitCompareArrows },
  ];
}

/** The thread picker in the docked and floating headers: recent chats, and the page that lists them all. */
function ThreadMenu({ threads, active }: { threads: Thread[]; active: Thread | null }) {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const away = (e: MouseEvent) => { if (!ref.current?.contains(e.target as Node)) setOpen(false); };
    document.addEventListener("mousedown", away);
    return () => document.removeEventListener("mousedown", away);
  }, [open]);
  const onKey = (e: ReactKeyboardEvent) => {
    if (e.key !== "Escape" || !open) return;
    e.preventDefault(); e.stopPropagation(); // close the menu, not the floating panel
    setOpen(false);
    ref.current?.querySelector<HTMLElement>("[aria-haspopup]")?.focus();
  };
  return (
    <div className="ask-tmenu" ref={ref} onKeyDown={onKey}>
      <button type="button" className="ask-tmenu-btn" aria-haspopup="true" aria-expanded={open} onClick={() => setOpen((o) => !o)}>
        <span>{active?.title ?? "New chat"}</span><ChevronDown size={14} aria-hidden />
      </button>
      {open && (
        <div className="ask-tmenu-pop">
          <p className="ask-tmenu-k">Recent chats</p>
          {threads.length === 0 && <p className="ask-tmenu-none">No chats yet.</p>}
          {threads.slice(0, 8).map((th) => (
            <button key={th.id} type="button" className="ask-tmenu-row" aria-current={th.id === active?.id || undefined}
              onClick={() => { askStore.openThread(th.id); setOpen(false); }}>
              <span>{th.title}</span><span className="ask-tmenu-n">{th.turns.length}</span>
            </button>
          ))}
          <Link href="/ask" className="ask-tmenu-all" onClick={() => askStore.setReturnTo(location.pathname + location.hash)}><List size={14} aria-hidden />All chats</Link>
        </div>
      )}
    </div>
  );
}

let appliedQuestion: string | undefined; // a remount after a mode switch must not refill the composer

/**
 * The chat. One thread state (components/ask/store.ts) shown in three places: `docked` in the map's sidebar,
 * `floating` over any route, and `page` at /ask. Every answer is a run on the binary (AI-04): with no model set up it
 * is the graph engine's answer, otherwise a model words it with checked citations.
 */
export default function Ask({ t, answer, onAnswer, onOpen, onCitation, context, initialQuestion, hrefFor, answerHref, variant = "docked" }: AskProps & { variant?: "docked" | "floating" | "page" }) {
  const s = useAsk();
  const thread = activeThread(s);
  const turns = useMemo(() => thread?.turns ?? [], [thread]);
  const scroll = useRef<HTMLDivElement>(null);
  const [ai, setAi] = useState<AiSettings>(DEFAULT_AI);
  const [agents, setAgents] = useState<Provider[]>([]);
  const [inspecting, setInspecting] = useState<Answer | null>(null);
  const [removed, setRemoved] = useState<string | null>(null); // the context chip the person dismissed
  const live = useLive();
  const { current: workspace } = useWorkspaces();
  const ws = live ? workspace?.id : undefined;
  // The selected node's name, for the chip: one read of the binary, not a list of every node.
  const selected = useWsRead<ApiNode>(ws, context && context !== "workspace" && context !== removed ? `nodes/${encodeURIComponent(context)}` : null);
  // a remount after a mode switch must not refill the composer with a question already handed over
  const handed = initialQuestion?.trim() && initialQuestion !== appliedQuestion ? initialQuestion : undefined;

  useEffect(() => setAi(loadAi()), []);
  // FE-22: Stop an answer, and open the retrieval inspector on the newest answer, from the keymap
  useAction("stop", () => stop());
  useAction("inspector", () => { const last = turns[turns.length - 1]; if (last) setInspecting(last.a); });
  // AI-10: the binary holds the choice, and keys from the old browser entry move there on first load.
  useEffect(() => {
    if (!live) return;
    let on = true;
    migrateOnce().catch(() => {}).finally(() => loadSelection().then((x) => { if (on) setAi((a) => ({ ...a, provider: x.provider, model: x.model, tier: x.tier, ultra: x.ultra, models: x.models })); }, () => {}));
    // Installed agents that are ready join the picker; the list is read once per mount.
    loadProviders().then((ps) => { if (on) setAgents(ps.filter((p) => p.agent?.state === "ready")); }, () => {});
    return () => { on = false; };
  }, [live]);
  // After a reload, reattach to the answer that was still running (ruling N8).
  useEffect(() => { if (live) resume(onAnswer); }, [live, onAnswer]);
  useEffect(() => { if (handed) appliedQuestion = handed; }, [handed]);
  useEffect(() => { if (!initialQuestion) appliedQuestion = undefined; }, [initialQuestion]);
  const update = useCallback((patch: Partial<AiSettings>) => setAi((x) => {
    const next = { ...x, ...patch };
    saveAi(next);
    if (live) saveSelection({ provider: next.provider, model: next.model, tier: next.tier, ultra: next.ultra, models: next.models }).catch(() => {});
    return next;
  }), [live]);
  const pick = useCallback((model: string, provider: string, effort?: ThinkingEffort) =>
    update({ model, provider, ...(effort ? { tier: TIER_OF[effort] } : {}) }), [update]);
  // Claude, OpenAI, Gemini and Grok are always offered; models added in settings appear as one more provider, and
  // each ready installed agent as another, priced as "uses your plan".
  const providers = useMemo<ModelPickerProvider[]>(() => [
    ...defaultModelProviders,
    ...(ai.models.length ? [{ id: "custom", name: "Your endpoint", icon: <Server aria-hidden />, models: ai.models.map((id) => ({ id, name: modelName(id), description: "Your endpoint" })) }] : []),
    ...agents.map((p) => ({ id: p.id, name: p.name, icon: <Terminal aria-hidden />, models: agentModels(p.id, p.models) })),
  ], [ai.models, agents]);
  const past = useMemo(() => getAskHistory(), []);
  const ctx = selected.data && selected.data.id === context && selected.data.kind !== "workspace" ? selected.data : null;
  const nav: Nav = { onOpen: onCitation ?? onOpen, hrefFor };
  const working = !!s.live && turns.some((x) => x.id === s.live);

  // A new question pins to the top of the view, and its answer streams in below it.
  useEffect(() => {
    const el = scroll.current, last = el?.querySelector<HTMLElement>(".ask-thread > li:last-child");
    if (el && last) el.scrollTop = last.offsetTop - 12;
  }, [turns.length, thread?.id]);

  const ask = (text: string, opts: { ids?: string[]; at?: number } = {}) =>
    run(text, ws, { ...opts, ultra: ai.ultra }, onAnswer);
  const submit = (text: string, opts: { ids?: string[] }) => {
    // The context chip is the subject only when the question names nothing itself ("@" or a typed name is the question's own).
    const ids = opts.ids?.length || !ctx || text.includes("@") ? opts.ids : [ctx.id];
    ask(text, { ids });
  };
  // Streaming text is not a live region (it would be read token by token). One short line says when an answer starts and ends.
  const [said, setSaid] = useState("");
  const was = useRef(working);
  useEffect(() => {
    if (working !== was.current) setSaid(working ? "Answering." : "Answer ready.");
    was.current = working;
  }, [working]);
  const empty = turns.length === 0;
  const starters = startersFor(ctx);
  const page = variant === "page";

  return (
    <div className={`ask is-${variant}`}>
      <p className="sh-sr" role="status">{said}</p>
      {!page && (
        <div className="ask-head">
          <ThreadMenu threads={s.threads} active={thread} />
          <button type="button" className="ask-icon" aria-label="New chat" title="New chat" disabled={empty} onClick={() => { askStore.newChat(); onAnswer(null); focusComposer(); }}>
            <SquarePen size={15} aria-hidden />
          </button>
          {variant === "docked" && <ModeSwitch current="docked" />}
        </div>
      )}
      <div className="ask-scroll" ref={scroll}>
        <div className="ask-col">
          {!page && <History turns={past} t={t} onRerun={(question, asOf) => ask(question, { at: asOf })} />}
          {empty ? (
            <div className="ask-empty">
              <AiMark size={page ? 36 : 28} />
              <h2>{ctx ? `Ask about ${ctx.name}` : "Ask about this codebase"}</h2>
              <p>Answers come from the map and cite the files they use, so you can check each one. Type @ to name a file, or / for a tool.</p>
              {!live && <p className="ask-notice" role="status">Ask needs the local Cartoline server. Open this page from cartoline open.</p>}
              <div className="ask-starters" aria-label="Suggested questions" role="group">
                {starters.map(({ q, icon: Icon }) => (
                  <button type="button" key={q} className="ask-starter" onClick={() => ask(q, ctx ? { ids: [ctx.id] } : {})}>
                    <span className="ask-starter-ic"><Icon size={15} aria-hidden /></span>{q}
                  </button>
                ))}
              </div>
            </div>
          ) : (
            <ol className="ask-thread">
              {turns.map((x) => (
                <TurnView
                  key={x.id} a={x.a} working={s.live === x.id} lit={answer === x.a} t={t} nav={nav}
                  onShow={() => onAnswer(x.a)} showHref={answerHref?.(x.id)} onInspect={() => setInspecting(x.a)}
                  onReask={(asOf) => ask(x.a.q, { at: asOf, ids: x.a.req?.mentions })}
                />
              ))}
            </ol>
          )}
        </div>
      </div>
      {inspecting && <Inspector answer={inspecting} onClose={() => setInspecting(null)} />}

      <div className="ask-composer">
        <div className="ask-col">
          {!empty && <p className="ask-label">Follow-up</p>}
          <Composer
            inputId={ASK_INPUT_ID}
            onSubmit={submit}
            busy={working}
            onStop={stop}
            context={ctx ? { id: ctx.id, name: ctx.name } : null}
            onClearContext={() => ctx && setRemoved(ctx.id)}
            initialQuestion={handed}
            placeholder={empty ? "Ask the map · @ a file · / a tool" : "Ask a follow-up · @ a file · / a tool"}
            value={s.draft}
            refs={s.refs}
            onDraftChange={(v, r) => askStore.setDraft(v, r)}
            picker={
              <ModelPicker
                providers={providers}
                value={ai.model}
                thinking={EFFORT_OF[ai.tier]}
                onValueChange={pick}
                side="top"
                align="end"
                className="ask-model"
                footer={<>
                  <button type="button" role="switch" aria-checked={ai.ultra} className="ask-switch" onClick={() => update({ ultra: !ai.ultra })}>
                    <span className="ask-switch-track" aria-hidden /> Ultra <span className="ask-switch-hint">sends more of the map</span>
                  </button>
                  <Link href="/settings/models" className="ask-manage">Manage models</Link>
                  <p className="ask-keynote">No model is set up yet, so answers come from the map only.</p>
                </>}
              />
            }
          />
          {page && <p className="ask-foot"><Info size={12} aria-hidden />Answers are drawn from the map as of the date shown on each one. Check the cited files.</p>}
        </div>
      </div>
    </div>
  );
}

/** The sidebar's Ask tab. While the chat floats, the tab says so and offers to dock it back. */
export function AskDocked(props: AskProps) {
  const s = useAsk();
  const move = useMoveAsk();
  if (s.mode !== "floating") return <Ask {...props} variant="docked" />;
  return (
    <div className="ask ask-away">
      <AiMark size={28} />
      <h2>The chat is floating</h2>
      <p>It sits in a panel over the map. Dock it here to keep the evidence it lights in view.</p>
      <div className="ask-away-acts">
        <button type="button" className="btn primary" onClick={() => move("docked")}>Dock it here</button>
        {s.float !== "open" && <button type="button" className="btn" onClick={() => { askStore.setFloat("open"); focusComposer(); }}>Show the panel</button>}
      </div>
    </div>
  );
}
