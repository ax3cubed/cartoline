"use client";

// The map route on the index (FE-06, FE-08). Served by the binary it draws the live index: the SVG map (ModeMap) up to
// I1's 2,000 drawn elements, WebGL above it. Around it: the mode and detail controls, the left rail, the right
// sidebar (Details and Ask), the legend, the node menu, filters, and the timeline. The date, compare, share and
// export machinery is unchanged from before the restoration.
import { useCallback, useEffect, useMemo, useRef, useState, type KeyboardEvent as ReactKey, type ReactNode } from "react";
import Link from "next/link";
import dynamic from "next/dynamic";
import { useRouter } from "next/navigation";
import { ArrowLeftRight, ChevronLeft, Copy, Flag, ListFilter, LogIn, LogOut, MessageSquare, MonitorOff, Orbit, PanelRight, Route, SearchX, Star, StarOff, TriangleAlert, X } from "lucide-react";
import type { Answer } from "@/lib/ask";
import type { GraphSlice, Reach, SearchResult } from "@/lib/api";
import { get } from "@/lib/api/client";
import { bump } from "@/lib/api/cache";
import { useCommits, useGraph, useMode, useServices, useStructure, useWorkspaces, wsRoute } from "@/lib/api/live";
import { endOfLocalDay, localDay } from "@/lib/api/at";
import { fmtDate, fmtNum } from "@/lib/date";
import AppShell, { ASK_EVENT, VIEW_TABS } from "../shell/AppShell";
import AddedHint from "../shell/AddedHint";
import { AskDocked } from "../Ask";
import { findTurn, askStore } from "../ask/store";
import Sidebar, { showSidebar } from "../sidebar/Sidebar";
import { useAction } from "../shell/keymap";
import EmptyState from "../shell/EmptyState";
import Timeline, { DAY, type Tick } from "../timeline/Timeline";
import { nearest } from "../timeline/bins";
import { toast } from "../shell/toast";
import { parse, safeBack, toLink, type ViewState } from "@/lib/viewState";
import { readTarget, writeTarget, type CodeTarget } from "@/lib/code/target";
import ShareBar from "./ShareBar";
import { download, fileName, MAX_SVG_ELEMENTS, pngFromSvg, svgFile, svgElements, type GLExport } from "./share";
import TableView from "./TableView";
import CorrectionList from "./CorrectionList";
import Details from "./Details";
import LinkInspector, { CorrectLink } from "./LinkInspector";
import { adaptiveAlt, ontologyAlt } from "./glModes";
import { goneLinks, recentLinks, seqClock, windowStart } from "./recent";
import { compare, hasLayout, layout as levelLayout, owners, rollUp, type Compared, type DiffState, type Level } from "./levels";
import { degrees, shown } from "./table";
import type { GLHover, GLLevel } from "./WebGLMap";
import { assign, tintCss, type ServiceInfo } from "./domains";
import { buildModel, bundle, descendants, fanIn, HIDDEN_BELOW, linkCounts, shortName, viewAt, type Depth, type MEdge, type Model } from "./graphModel";
import { fromPlane, networkLayout, ontologyLayout } from "./graphLayout";
import ModeMap, { MODES, sharedCam, type LayoutMode, type MapControls } from "./ModeMap";
import NodeMenu, { type MenuItem, type MenuReq, type MenuTarget } from "./NodeMenu";
import Rail, { DOMAIN_PREFIX } from "./Rail";
import Legend from "./Legend";
import { EdgePanel, WorkspacePanel } from "./Panels";
import { MapFailed, MapOpening } from "./MapStates";
import "./liveMap.css";

// sigma and graphology load with the WebGL map, not with every page
const WebGLMap = dynamic(() => import("./WebGLMap"), { ssr: false });
// SRV-08: the code and diff overlay, in its own chunk (with its highlighter), fetched when it first opens
const CodeOverlay = dynamic(() => import("../code/CodeOverlay"), { ssr: false });

/** The map route on the index. Without the binary (a static host, `pnpm dev`) there is no index to draw. */
export default function MapRoute() {
  const mode = useMode();
  if (mode === "live") return <LiveMap />;
  if (mode === "checking") return null;
  return (
    <div className="sh-frame"><AppShell /><div className="sh-body">
      <EmptyState icon={MonitorOff} title="The map draws your index" body="Nothing answered at this address, so there is no index to draw. Open the app from the CLI with cartoline open." />
    </div></div>
  );
}

/** I1: the SVG path draws at most this many nodes plus links; above it the WebGL map (FE-08) takes over. */
const MAX_DRAWN = 2000;
const n = (k: number, what: string) => `${fmtNum(k)} ${what}${k === 1 ? "" : "s"}`;
const token = (i: number) => (i >= 0 && i < 6 ? `--hue-${i + 1}` : "--steel");
const NOUN: Record<Level, { one: string; many: string }> = { service: { one: "service", many: "services" }, module: { one: "module", many: "modules" }, file: { one: "file", many: "files" } };
const LOD: Record<Depth, Level> = { 1: "service", 2: "module", 3: "file" };
const DEPTH: Record<Level, Depth> = { service: 1, module: 2, file: 3 };
const RAIL_KEY = "cartoline:rail";
const PINS_KEY = "cartoline:pins";
const LINK_KINDS: [string, string][] = [["all", "All links"], ["imports", "Imports"], ["calls", "Calls"], ["http", "HTTP"], ["event", "Events"], ["db", "Database"]];
const MIN_USED = [0, 1, 2, 5, 10];

/** Hash state the views link with: #focus=<id>, #trace=<id>, #commit=<sha>, each with an optional &back=<route>. */
const readHash = () => new URLSearchParams(typeof location === "undefined" ? "" : location.hash.slice(1));
/** FE-19: the one phone-and-tablet breakpoint for the map; CSS says the same in `max-width: 900px`. */
const narrow = () => window.matchMedia("(max-width: 900px)").matches;
const backLabel = (route: string) => VIEW_TABS.find((t) => t.href === route)?.label ?? route.split("/").filter(Boolean).pop() ?? "map";
const typing = (t: EventTarget | null) => t instanceof HTMLElement && (t.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName));

function LiveMap() {
  const { current, loading: wsLoading } = useWorkspaces();
  const ws = current?.id;
  const [day, setDay] = useState(""); // the date field: "" = now; else a local YYYY-MM-DD
  const [knob, setKnob] = useState<string | null>(null); // the timeline's commit, as it moves
  const [sha, setSha] = useState(""); // the commit the map is drawn at, a moment after the knob rests
  const at = sha || (day ? endOfLocalDay(day) : "");
  const [show, setShow] = useState<"map" | "table">("map");
  const [lm, setLm] = useState<LayoutMode>("network");
  const [group, setGroup] = useState<"domain" | "none">("domain");
  const [recentOn, setRecentOn] = useState(true);
  const [fixId, setFixId] = useState<string | null>(null); // "Mark link as wrong" from the menu: the link whose dialog is open
  const [adaptSeen, setAdaptSeen] = useState(false); // the WebGL map lays Adaptive out once it is asked for
  const [detail, setDetail] = useState<Depth | "auto">("auto");
  const [autoDepth, setAutoDepth] = useState<Depth>(1);
  const [kind, setKind] = useState("all");
  const [weak, setWeak] = useState(false);
  const [minUsed, setMinUsed] = useState(0);
  const [cnt, setCnt] = useState<{ total: number; shown: number; depth: Depth } | null>(null);
  const firstRead = useRef(true);
  const [filter, setFilter] = useState("");
  const [cmp, setCmp] = useState<{ a: number; b: number } | null>(null);
  const [side, setSide] = useState(false);
  const [glLevel, setGlLevel] = useState<Level>("service");
  const [lost, setLost] = useState(false);
  const [forceGL, setForceGL] = useState(false);
  const [back, setBack] = useState<string | null>(null);
  const [trace, setTrace] = useState<{ id: string; nodes: Set<string>; links: Set<string> } | null>(null);
  const [focusTick, setFocusTick] = useState(0);
  const glExport = useMemo<GLExport>(() => ({}), []);
  const ctl = useMemo<MapControls>(() => ({}), []);
  const [flyLevel, setFlyLevel] = useState<{ level: Level; n: number }>({ level: "service", n: 0 });
  const [focusId, setFocusId] = useState<string | null>(null);
  const [scopeId, setScopeId] = useState<string | null>(null);
  const [edge, setEdge] = useState<MEdge | null>(null);
  const [railOpen, setRailOpen] = useState(true);
  const [pins, setPins] = useState<Set<string>>(new Set());
  const [menu, setMenu] = useState<MenuReq | null>(null);
  const [answer, setAnswer] = useState<Answer | null>(null);
  const [glHover, setGlHover] = useState<GLHover | null>(null);
  const router = useRouter();
  const [glLink, setGlLink] = useState<string | null>(null);
  const [askQ, setAskQ] = useState<string | undefined>(undefined);

  // a workspace past the SVG map's size starts fetching the WebGL map before its data arrives
  // FE-19: below 900px the table is the default and the map a tab, so sigma waits until the map tab is opened
  useEffect(() => { if (show === "map" && (current?.files ?? 0) > MAX_DRAWN / 2) void import("./WebGLMap").then((m) => m.loadLibs()); }, [current?.files, show]);
  const g = useGraph(ws, at);
  const s = g.data;
  const nowG = useGraph(ws, "");
  const structure = useStructure(ws).data;
  const svcList = useServices(ws);
  // the map's data is the slice and the structure it rolls up into (FE-08's gate is timed from here)
  useEffect(() => { if (s && structure && !performance.getEntriesByName("cartoline:map-data").length) performance.mark("cartoline:map-data"); }, [s, structure]);
  const commitRes = useCommits(ws);
  const commitList = commitRes.data;
  const commits: Tick[] = useMemo(() => (commitList ?? []).map((c) => ({ sha: c.sha, ms: Date.parse(c.date), repo: c.repo, message: c.message })), [commitList]);
  const bySha = useMemo(() => new Map(commits.map((c) => [c.sha, c])), [commits]);
  const days = useMemo(() => Int32Array.from(commits, (c) => Math.floor(c.ms / DAY)), [commits]);
  const dateOf = useCallback((h: string) => { const c = bySha.get(h); return c ? fmtDate(c.ms, "dmy") : undefined; }, [bySha]);
  const [today] = useState(() => Date.now());

  // the knob moves at once; the map follows when it rests, so dragging never waits on a slice
  useEffect(() => {
    if (knob === null) return;
    const t = setTimeout(() => setSha(knob), 120);
    return () => clearTimeout(t);
  }, [knob]);
  const pickCommit = (h: string | null) => {
    setKnob(h ?? "");
    const c = h ? bySha.get(h) : undefined;
    setDay(c ? localDay(new Date(c.ms)) : "");
  };
  const t = knob ? bySha.get(knob)?.ms ?? today : knob === "" ? today : day ? Date.parse(endOfLocalDay(day)) : today;
  /** The commit at or before `ms`, as `at=`; past the last commit, now. */
  const atOf = (ms: number) => {
    const i = nearest(days, ms);
    if (i < 0 || ms >= today) return "";
    return commits[i].ms > ms + DAY ? (i > 0 ? commits[i - 1].sha : "") : commits[i].sha;
  };
  const bAt = cmp ? atOf(cmp.b) : null;
  const gB = useGraph(cmp ? ws : undefined, bAt ?? "");
  const sB = cmp ? gB.data : undefined;
  // compare runs earlier against later, whichever handle is which
  const bEarlier = cmp ? cmp.b < cmp.a : false;

  // the code overlay (#code=, #diff=): written back with replaceState, so it never re-reads the rest of the hash
  const [codeT, setCodeT] = useState<CodeTarget | null>(null);
  const openCode = useCallback((t: CodeTarget | null) => {
    setCodeT(t);
    history.replaceState(null, "", `${location.pathname}${location.search}#${writeTarget(location.hash, t)}`);
  }, []);

  // the hash: #focus, #trace, #commit, #back, #lod, #renderer=webgl, #ask, #answer, #code, #diff
  const pendingFocus = useRef<string | null>(null);
  useEffect(() => {
    const read = () => {
      const p = readHash();
      if (p.get("renderer") === "webgl") setForceGL(true);
      // FE-17: the hash is read against the schema (lib/viewState.ts); a link is another person's input
      const v = parse(location.hash);
      setBack(safeBack(v.back));
      if (p.has("v")) {
        // a share link is the whole view: what it doesn't name goes back to its default
        setDay(""); setKnob(null); setSha(""); setCmp(null); setSide(false); setShow(narrow() ? "table" : "map"); setFilter(""); setTrace(null); setSelKey(null);
        setDetail("auto"); setKind("all"); setMinUsed(0); setWeak(false); setFocusId(null); setEdge(null); setLm("network");
      }
      if (v.t) { setDay(v.t); setKnob(null); setSha(""); }
      if (v.commit) { setSha(v.commit); setKnob(v.commit); }
      if (v.cmp) setCmp(v.cmp);
      if (v.view) { setShow(v.view === "table" ? "table" : "map"); setSide(v.view === "side"); }
      else if (firstRead.current && !p.has("v") && narrow()) setShow("table");
      firstRead.current = false;
      if (v.q !== undefined) setFilter(v.q);
      if (v.mode) setLm(v.mode);
      if (v.kinds?.length) setKind(v.kinds[0]);
      if (v.minc !== undefined) setWeak(v.minc < HIDDEN_BELOW);
      if (v.lod) { setGlLevel(v.lod); setDetail(DEPTH[v.lod]); setFlyLevel((f) => ({ level: v.lod as Level, n: f.n + 1 })); }
      const f = v.focus ?? v.trace;
      if (f) pendingFocus.current = f;
      if (v.focus) pendingFocusView.current = true;
      if (v.trace) void traceFrom(v.trace);
      setCodeT(readTarget(location.hash));
      // an answer from the /ask page: its evidence is lit here
      const an = p.get("answer");
      const hit = an ? findTurn(an) : null;
      if (hit) { askStore.openThread(hit.thread.id); setAnswer(hit.turn.a); }
      setFocusTick((k) => k + 1);
    };
    // Ask on the map (#ask, #ask=<question>, the header's Ask): the sidebar's Ask tab, or the floating chat while it floats
    const askHash = () => { const a = readHash(); if (a.has("ask")) { const q = a.get("ask")?.trim(); if (q) setAskQ(q); window.dispatchEvent(new Event(ASK_EVENT)); } };
    read(); askHash();
    window.addEventListener("hashchange", read);
    window.addEventListener("hashchange", askHash);
    return () => { window.removeEventListener("hashchange", read); window.removeEventListener("hashchange", askHash); };
    // traceFrom reads the workspace when it runs
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  const pendingFocusView = useRef(false);

  // the rail and the pins remember themselves
  useEffect(() => {
    try {
      const r = localStorage.getItem(RAIL_KEY);
      setRailOpen(r === null ? !window.matchMedia("(max-width: 900px)").matches : r === "1");
      setPins(new Set(JSON.parse(localStorage.getItem(PINS_KEY) ?? "[]")));
    } catch { /* storage unavailable */ }
  }, []);
  const toggleRail = () => setRailOpen((o) => { try { localStorage.setItem(RAIL_KEY, o ? "0" : "1"); } catch { /* storage unavailable */ } return !o; });
  const togglePin = (id: string) => {
    const next = new Set(pins);
    if (next.has(id)) next.delete(id); else next.add(id);
    setPins(next);
    try { localStorage.setItem(PINS_KEY, JSON.stringify([...next])); } catch { /* storage unavailable */ }
    return next.has(id);
  };

  // a commit from the hash is looked up in the index's own list: a short sha becomes the full one, an unknown one is dropped
  useEffect(() => {
    if (!sha || !commitList || bySha.has(sha)) return;
    const hit = sha.length >= 7 ? commits.filter((c) => c.sha.startsWith(sha)) : [];
    if (hit.length === 1) { setSha(hit[0].sha); setKnob(hit[0].sha); return; }
    setSha(""); setKnob(null);
    toast("That link names a commit this index doesn't have, so the map shows now.");
  }, [sha, commitList, bySha, commits]);

  // ---------- what is drawn ----------
  const size = s ? s.nodes.id.length + s.links.from.length : 0;
  // a workspace with more files than the SVG map draws is WebGL before its slice arrives, so sigma starts at once
  const gl = forceGL || size > MAX_DRAWN || (!s && (current?.files ?? 0) > MAX_DRAWN);
  const nowSlice = nowG.data;
  // an index with stored positions (I2) serves the service and module levels too; one without has them rolled up here
  const served = hasLayout(nowSlice);
  const lvWs = gl && served ? ws : undefined;
  const svcA = useGraph(lvWs, at, "service"), modA = useGraph(lvWs, at, "module");
  const svcB = useGraph(cmp ? lvWs : undefined, bAt ?? "", "service"), modB = useGraph(cmp ? lvWs : undefined, bAt ?? "", "module");
  // the levels now carry the index's discs, which both maps' Network is drawn from (I2)
  const svcNow = useGraph(served ? ws : undefined, "", "service"), modNow = useGraph(served ? ws : undefined, "", "module");
  const cA = useMemo<Compared | null>(() => (cmp && s && sB ? (bEarlier ? compare(sB, s) : compare(s, sB)) : null), [cmp, s, sB, bEarlier]);
  /** The file-level slice the map, the table and the rail read: the date's, or both dates' union in compare. */
  const fileSlice = cA?.slice ?? s;
  const vis = useMemo(() => (fileSlice ? shown(fileSlice, filter) : { nodes: [], links: [] }), [fileSlice, filter]);
  const deg = useMemo(() => (fileSlice ? degrees(fileSlice) : { inn: [], out: [] }), [fileSlice]);

  // ---------- the model, the domains and the layouts (workspace now, so they hold still while the date moves) ----------
  const nowModel = useMemo(() => (structure && nowSlice ? buildModel(structure, nowSlice) : null), [structure, nowSlice]);
  const model = useMemo<Model | null>(() => (structure && fileSlice ? (fileSlice === nowSlice ? nowModel : buildModel(structure, fileSlice)) : null), [structure, fileSlice, nowSlice, nowModel]);
  const fanNow = useMemo(() => (nowModel && nowSlice ? fanIn(viewAt(nowModel, nowSlice, { depth: 1 }).edges) : new Map<string, number>()), [nowModel, nowSlice]);
  const dm = useMemo(() => {
    const list: ServiceInfo[] = svcList.data
      ? svcList.data.map((x) => ({ id: x.id, name: x.name, domain: x.domain, paths: x.paths, repo: x.repo }))
      : (structure?.services ?? []).map((x) => ({ id: x.id, name: x.name, paths: [x.path] }));
    return assign(list, (id) => fanNow.get(id) ?? 0);
  }, [svcList.data, structure, fanNow]);
  // ---------- the index's plane (I2): stored positions, the same for every date shown ----------
  const nowServed = useMemo(() => (served && !svcNow.error && !modNow.error ? { service: svcNow.data, module: modNow.data } : undefined),
    [served, svcNow.data, svcNow.error, modNow.data, modNow.error]);
  const plane = useMemo(() => {
    if (!nowSlice || !structure) return null;
    if (nowServed && (!nowServed.service || !nowServed.module)) return null; // the index's discs are on their way
    return levelLayout(nowSlice, structure, undefined, nowServed);
  }, [nowSlice, structure, nowServed]);
  // Network is the plane when the index stored one; an index with no layout rows yet (or a failed level read) is
  // laid out here. Either way it is the workspace now, so scrubbing never moves a node.
  const layouts = useMemo(() => {
    if (!nowModel) return null;
    if (nowServed && !plane) return null; // the index's discs are on their way
    return { network: plane && hasLayout(nowServed?.service) ? fromPlane(nowModel, plane, dm) : networkLayout(nowModel, dm), ontology: ontologyLayout(nowModel) };
  }, [nowModel, dm, nowServed, plane]);
  const hueOf = useCallback((svc: string) => tintCss(dm.tintOf(svc)), [dm]);

  // ---------- the rail's figures: links touching each node now, and 90 days before the date shown ----------
  const thenAt = useMemo(() => {
    const ms = t - 90 * DAY;
    let k = -1;
    for (let i = 0; i < commits.length; i++) if (commits[i].ms <= ms) k = i; else break;
    return k < 0 ? undefined : commits[k].sha;
  }, [t, commits]);
  const thenG = useGraph(!gl && !cmp ? ws : undefined, thenAt ?? "");
  const railNow = useMemo(() => (model && fileSlice ? linkCounts(model, fileSlice, weak) : new Map<string, number>()), [model, fileSlice, weak]);
  const railThen = useMemo(() => {
    if (!structure || !thenG.data || !thenAt) return undefined;
    return linkCounts(buildModel(structure, thenG.data), thenG.data, weak);
  }, [structure, thenG.data, thenAt, weak]);

  // ---------- the WebGL map's levels (FE-08) ----------
  const glL = gl ? plane : null;
  const holderSvc = useMemo(() => new Map([...(structure?.services ?? []).map((x) => [x.id, x.id] as const), ...(structure?.modules ?? []).map((m) => [m.id, m.service] as const)]), [structure]);
  const glLevels = useMemo(() => {
    if (!gl || !structure || !s) return null;
    type R = { data?: GraphSlice; error?: unknown };
    // the index's levels when it serves them; rolled up here when it has no layout or the read failed
    const one = (x: GraphSlice, sv: R, md: R) => {
      const own = owners(x, structure);
      if (served && sv.data && md.data && !sv.error && !md.error) return { own, service: sv.data, module: md.data };
      return { own, service: rollUp(x, structure, "service", own), module: rollUp(x, structure, "module", own) };
    };
    const waiting = (r: R) => served && !r.data && !r.error;
    if (waiting(svcA) || waiting(modA) || (sB && (waiting(svcB) || waiting(modB)))) return null;
    const A = one(s, svcA, modA), B = sB ? one(sB, svcB, modB) : null;
    const pair = (lv: "service" | "module" | "file") => {
      const a = lv === "file" ? s : A[lv];
      if (!B || !sB) return { slice: a };
      const b = lv === "file" ? sB : B[lv];
      const c = bEarlier ? compare(b, a) : compare(a, b);
      return { slice: c.slice, diff: { node: c.node, link: c.link } };
    };
    const file = pair("file");
    const fOwn = owners(file.slice, structure);
    const svcOf = (k: number) => (k >= 0 ? structure.services[k].id : "");
    const out: Record<Level, GLLevel> = {
      service: { ...pair("service"), service: () => "" },
      module: { ...pair("module"), service: () => "" },
      file: { ...file, service: (i) => svcOf(fOwn.service[i]), holder: (i) => (fOwn.module[i] >= 0 ? structure.modules[fOwn.module[i]].id : svcOf(fOwn.service[i])) },
    };
    out.service.service = (i) => out.service.slice.nodes.id[i];
    out.module.service = (i) => holderSvc.get(out.module.slice.nodes.id[i]) ?? "";
    return out;
  }, [gl, structure, s, sB, bEarlier, holderSvc, served, svcA.data, svcA.error, modA.data, modA.error, svcB.data, svcB.error, modB.data, modB.error]); // eslint-disable-line react-hooks/exhaustive-deps
  // FE-12: the WebGL map draws what the table lists, under the same filter
  const clock = useMemo(() => seqClock((commitList ?? []).map((c) => ({ seq: c.seq, ms: Date.parse(c.date) }))), [commitList]);
  const tNow = Math.min(t, today);
  // the highlight's removed half: what was live at the window's start and is gone at the date (not in compare)
  const goneAt = recentOn && !cmp ? windowStart(commits, tNow) : undefined;
  const goneWs = goneAt ? ws : undefined;
  const goneG = useGraph(goneWs, goneAt ?? "");
  const goneSvc = useGraph(gl && served ? goneWs : undefined, goneAt ?? "", "service"), goneMod = useGraph(gl && served ? goneWs : undefined, goneAt ?? "", "module");
  // both ends must answer the same window: while either loads, no ghost is drawn rather than a wrong one
  const goneReady = !!goneAt && !g.loading && !goneG.loading && !!goneG.data;
  const glGone = useMemo(() => {
    if (!gl || !goneReady || !glLevels || !structure || !goneG.data || glLevels.file.diff) return null;
    const then = goneG.data;
    // the levels as glLevels reads them: the index's when it serves them, else rolled up here
    const level = (lv: "service" | "module") => {
      const r = lv === "service" ? goneSvc : goneMod;
      if (!served || r.error) return rollUp(then, structure, lv);
      return r.loading ? undefined : r.data;
    };
    const out = {} as Record<Level, GraphSlice | undefined>;
    for (const lv of ["service", "module", "file"] as Level[]) {
      const t0 = lv === "file" ? then : level(lv);
      out[lv] = t0 ? goneLinks(t0, glLevels[lv].slice) : undefined;
    }
    return out;
  }, [gl, goneReady, glLevels, structure, goneG.data, served, goneSvc, goneMod]);
  const glDrawn = useMemo(() => {
    const f = filter.trim().toLowerCase();
    if (!glLevels) return glLevels;
    const out = {} as Record<Level, GLLevel>;
    for (const lv of ["service", "module", "file"] as Level[]) {
      const x = glLevels[lv];
      out[lv] = { ...x, hide: f ? x.slice.nodes.name.map((nm) => !nm.toLowerCase().includes(f)) : undefined, recent: recentOn && !x.diff ? recentLinks(x.slice, clock, tNow) : undefined, gone: recentOn && !x.diff ? glGone?.[lv] : undefined };
    }
    return out;
  }, [glLevels, filter, recentOn, clock, tNow, glGone]);
  // Adaptive and Ontology on the WebGL map: laid out from the workspace now, so they hold still while the date moves
  useEffect(() => { if (lm === "adaptive") setAdaptSeen(true); }, [lm]);
  const glRolled = useMemo(() => (gl && adaptSeen && nowSlice && structure ? { svc: rollUp(nowSlice, structure, "service"), mod: rollUp(nowSlice, structure, "module") } : null), [gl, adaptSeen, nowSlice, structure]);
  const glAdaptive = useMemo(() => (glL && glRolled ? adaptiveAlt(glL, (m) => holderSvc.get(m), glRolled.svc, glRolled.mod) : null), [glL, glRolled, holderSvc]);
  const glOntology = useMemo(() => (gl && lm === "ontology" && glL && nowModel ? ontologyAlt(nowModel, glL) : null), [gl, lm, glL, nowModel]);
  const glAlt = lm === "adaptive" ? glAdaptive : lm === "ontology" ? glOntology : null;
  /** The 30-day highlight on the SVG map: file links added in the 30 days up to the date shown (not in compare). */
  const recentFile = useMemo(() => (recentOn && fileSlice && !cA ? recentLinks(fileSlice, clock, tNow) : undefined), [recentOn, fileSlice, cA, clock, tNow]);
  const goneFile = useMemo(() => (!gl && goneReady && fileSlice && !cA && goneG.data ? goneLinks(goneG.data, fileSlice) : undefined), [gl, goneReady, fileSlice, cA, goneG.data]);
  const levelSlice: GraphSlice | undefined = gl ? glLevels?.[glLevel].slice : fileSlice;
  const levelDiff = gl ? glLevels?.[glLevel].diff : cA ? { node: cA.node, link: cA.link } : undefined;
  const levelVis = useMemo(() => (gl && levelSlice ? shown(levelSlice, filter) : vis), [gl, levelSlice, filter, vis]);
  const levelDeg = useMemo(() => (gl && levelSlice ? degrees(levelSlice) : deg), [gl, levelSlice, deg]);

  // ---------- selection: a node id at a level, kept across dates ----------
  const [sel, setSelKey] = useState<{ level: Level; id: string } | null>(null);
  const panel = useRef<HTMLElement>(null);
  const back$ = useRef<HTMLElement | null>(null); // where Escape in the details panel returns focus
  const selLevel: Level = sel?.level ?? (gl ? glLevel : "file");
  // the SVG map selects a service or module too: Details reads it from the level's roll-up
  const rolled = useMemo(() => {
    if (gl || !structure || !fileSlice || !sel || sel.level === "file") return null;
    return rollUp(fileSlice, structure, sel.level, owners(fileSlice, structure));
  }, [gl, structure, fileSlice, sel]);
  const selSlice = gl ? glLevels?.[selLevel].slice : sel && sel.level !== "file" ? rolled ?? undefined : fileSlice;
  // id -> index, once per slice: a render reads it in O(1) instead of scanning 20k ids
  const selIndex = useMemo(() => (selSlice ? new Map(selSlice.nodes.id.map((id, i) => [id, i] as const)) : null), [selSlice]);
  const selIdx = sel && selIndex ? selIndex.get(sel.id) ?? -1 : -1;
  const selI = selIdx >= 0 ? selIdx : null;
  const select = (i: number | null, level: Level = gl ? glLevel : "file") => {
    const sl = gl ? glLevels?.[level].slice : level === "file" ? fileSlice : selSlice;
    setSelKey(i === null || !sl ? null : { level, id: sl.nodes.id[i] });
    setEdge(null);
  };
  /** Show a node's details (and light it on the map). The id may be a service, a module or a file. */
  const selectId = (id: string, opts: { details?: boolean; fly?: boolean } = {}) => {
    if (!s) return;
    const lv: Level = holderSvc.has(id) ? (structure?.services.some((x) => x.id === id) ? "service" : "module") : "file";
    setEdge(null);
    setSelKey({ level: lv, id });
    setFocusTick((k) => k + 1);
    // a click on the map never moves the camera under the pointer; nor does anything while the focus view covers the
    // WebGL canvas, so Back returns to the camera the person left
    if (opts.fly !== false && !(gl && focusId)) setFly((k) => k + 1);
    if (opts.details !== false) showSidebar("details");
  };
  const [fly, setFly] = useState(0);
  /** The focus (ego) view of a node: "Depends on" and "Used by". On the WebGL map it opens over the canvas. */
  const openEgo = (id: string) => {
    selectId(id, { fly: false });
    const x = model?.byId.get(id);
    if (x && x.kind !== "workspace") setFocusId(id);
  };
  /** A pick from search, a pin or a #focus= link: the focus view on the SVG map; on WebGL, select and fly to it, unless
   * the focus view is already open over the canvas, where it moves to the pick (a leaf click walks neighbours). */
  const openFocus = (id: string) => (gl && !focusId ? selectId(id) : openEgo(id));
  /** A search pick. A symbol's id names no map node: it opens the file that defines it, found by its path (and service,
   * when two repositories share a path). O(files), once per pick. */
  const pickFound = (h: SearchResult) => {
    if (h.kind === "concept") return router.push("/concepts");
    if (h.kind === "operation") return router.push("/contracts");
    if (h.kind !== "symbol") return openFocus(h.id);
    const fs = fileSlice?.nodes;
    let hit: string | null = null;
    if (fs) for (let i = 0; i < fs.id.length; i++) {
      if (fs.kind[i] !== "file" || fs.name[i] !== h.path) continue;
      hit = fs.id[i];
      if (!h.service || model?.byId.get(hit)?.service === h.service) break;
    }
    if (hit) openFocus(hit);
    else toast(`${h.path} isn't on the map at this date, so it was left out.`);
  };
  // a #focus= waits for the data it names
  useEffect(() => {
    const f = pendingFocus.current;
    if (!f || !s || !structure) return;
    pendingFocus.current = null;
    // an id from a link is a name to look up: one the index doesn't have is dropped, never followed
    if (!s.nodes.id.includes(f) && !holderSvc.has(f)) { toast("That link names something this index doesn't have at this date, so it was left out."); return; }
    if (pendingFocusView.current) { pendingFocusView.current = false; openFocus(f); } else selectId(f);
    // selectId reads the current slice and structure
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [s, structure, model, focusTick]);

  const clearSel = () => { setSelKey(null); setEdge(null); setGlLink(null); };
  // the overlay's props stay the same across hovers, so the memoized overlay doesn't render with the map: its jump is
  // one stable function (and its path, below, is looked up only when its file or the slice changes)
  const jumpTo = useCallback((h: string) => {
    setKnob(h);
    const c = bySha.get(h);
    setDay(c ? localDay(new Date(c.ms)) : "");
  }, [bySha]);
  // while the code overlay is open, picking a file (on the map, in the rail or in search) opens it there: a way to reach one
  // file in a dense cluster without zooming in on it. Compared with the overlay's own file, not only the last
  // selection: the first file picked after opening it from a link, or after selecting a service or closing Details,
  // switches it too. A selection that didn't change (the overlay moved by a link or its own buttons) leaves it be.
  const lastSel = useRef<string | null>(null);
  useEffect(() => {
    const id = sel?.level === "file" ? sel.id : null;
    const prev = lastSel.current;
    lastSel.current = id;
    if (!id || id === prev || !codeT || codeT.node === id) return;
    openCode(codeT.kind === "diff" ? { kind: "diff", node: id, dsha: codeT.dsha, dmode: codeT.dmode } : { kind: "code", node: id });
  }, [sel, codeT, openCode]);
  // FE-22: these keys come from <Shortcuts>, so the keymap in Settings rules them
  useAction("back", () => {
    const inPanel = panel.current?.contains(document.activeElement);
    if (focusId) { setFocusId(null); return; }
    if (answer) setAnswer(null);
    clearSel();
    if (inPanel) back$.current?.focus();
  });
  useAction("now", () => { setDay(""); setKnob(null); setSha(""); });
  useAction("modes", (h) => { setLm(h.key === "1" ? "network" : h.key === "2" ? "adaptive" : "ontology"); setShow("map"); });
  useAction("table", () => setShow((v) => (v === "map" ? "table" : "map")));
  useAction("zoom", (h) => ctl.zoomBy?.(h.key === "+" ? 1.35 : 1 / 1.35));
  useAction("rail", toggleRail);
  useAction("pin", () => { if (sel) { const m = model?.byId.get(sel.id); toast(togglePin(sel.id) ? `Pinned ${m ? shortName(m) : sel.id}` : `Unpinned ${m ? shortName(m) : sel.id}`); } });
  useAction("focus", () => { if (sel && !typing(document.activeElement)) openEgo(sel.id); });
  const open = (i: number, from: HTMLElement) => { select(i); back$.current = from; requestAnimationFrame(() => panel.current?.focus()); };

  async function traceFrom(id: string) {
    const w = ws ?? current?.id;
    if (!w) { pendingFocus.current = id; return; }
    try {
      const r = await get<Reach>(wsRoute(w, "reach")!, { node: id, direction: "out", at: at || "now" });
      setTrace({ id, nodes: new Set(r.data.nodes), links: new Set(r.data.links) });
    } catch { setTrace(null); }
  }
  const traceSet = useMemo(() => {
    if (!trace) return null;
    if (!gl || glLevel === "file" || !structure || !s) return trace.nodes;
    // a traced file lights the service or module that holds it
    const own = owners(s, structure), out = new Set<string>();
    s.nodes.id.forEach((id, i) => {
      if (!trace.nodes.has(id)) return;
      const k = glLevel === "module" && own.module[i] >= 0 ? structure.modules[own.module[i]].id : own.service[i] >= 0 ? structure.services[own.service[i]].id : "";
      if (k) out.add(k);
    });
    return out;
  }, [trace, gl, glLevel, structure, s]);
  /** What the SVG map lights: a trace's nodes, else an answer's evidence, each with the holders above them. */
  const highlight = useMemo(() => {
    const src = trace ? trace.nodes : answer ? new Set(answer.nodes) : null;
    if (!src || !model) return null;
    const out = new Set<string>();
    for (const id of src) for (let x = model.byId.get(id); x; x = x.parent ? model.byId.get(x.parent) : undefined) out.add(x.id);
    return out;
  }, [trace, answer, model]);

  /** Side by side: the second pane takes the first one's camera, so both move as one (I4). */
  const camHolder = useMemo(() => ({} as { cam?: unknown }), [side, cmp === null]); // eslint-disable-line react-hooks/exhaustive-deps
  const shared = useMemo(() => sharedCam(), [side, cmp === null]); // eslint-disable-line react-hooks/exhaustive-deps

  // the rail's pick scopes the map; the path filter does too (everything else dims)
  const scope = useMemo(() => {
    if (!model) return null;
    const f = filter.trim().toLowerCase();
    if (f) {
      const out = new Set<string>();
      for (const x of model.nodes) {
        if (x.kind === "workspace" || !(x.name.toLowerCase().includes(f) || x.path.toLowerCase().includes(f))) continue;
        for (const id of descendants(model, x.id)) out.add(id);
        for (let p: typeof x | undefined = x; p; p = p.parent ? model.byId.get(p.parent) : undefined) out.add(p.id);
      }
      return out;
    }
    if (!scopeId) return null;
    if (scopeId.startsWith(DOMAIN_PREFIX)) {
      const d = dm.domains.find((x) => x.id === scopeId.slice(DOMAIN_PREFIX.length));
      if (!d) return null;
      const out = new Set<string>();
      for (const sid of d.services) if (model.byId.has(sid)) for (const id of descendants(model, sid)) out.add(id);
      return out;
    }
    return model.byId.has(scopeId) ? descendants(model, scopeId) : null;
  }, [model, filter, scopeId, dm]);
  const railPick = (id: string) => {
    setScopeId((c) => (c === id ? null : id));
    if (!id.startsWith(DOMAIN_PREFIX)) selectId(id);
  };

  // id -> name, built once per slice so a hover's lookups are O(1)
  const names = useMemo(() => {
    const m = new Map<string, string>();
    for (const x of structure?.services ?? []) m.set(x.id, x.name);
    for (const x of structure?.modules ?? []) m.set(x.id, x.name);
    if (fileSlice) fileSlice.nodes.id.forEach((id, i) => m.set(id, fileSlice.nodes.name[i]));
    return m;
  }, [fileSlice, structure]);
  const nameOf = useCallback((id: string) => names.get(id) ?? id, [names]);
  const codeNode = codeT?.node;
  const codePath = useMemo(() => (codeNode ? nameOf(codeNode) : ""), [codeNode, nameOf]);

  // ---------- the node menu ----------
  const openMenu = (target: MenuTarget, atPt: { x: number; y: number } | null, from: Element) => setMenu({ target, at: atPt, from });
  const copyPath = async (path: string) => {
    let ok = false;
    try { await navigator.clipboard.writeText(path); ok = true; } catch {
      // clipboard API blocked (no permission, not a secure context): fall back to a hidden textarea
      const ta = Object.assign(document.createElement("textarea"), { value: path, readOnly: true });
      ta.style.cssText = "position:fixed;opacity:0;pointer-events:none";
      document.body.append(ta);
      ta.select();
      try { ok = document.execCommand("copy"); } catch { /* nothing left to try */ }
      ta.remove();
    }
    toast(ok ? `Copied ${path}` : "Couldn't copy the path. It's shown in Details to select by hand.");
  };
  const askAbout = (id: string, q?: string) => { selectId(id, { details: false }); if (q) setAskQ(q); window.dispatchEvent(new Event(ASK_EVENT)); };
  /** The line a link target names, found among the lines drawn at the depth in view. */
  const edgeOf = (a: string, b: string): MEdge | null => {
    if (!model || !fileSlice) return null;
    const depth: Depth = focusId ? 2 : cnt?.depth ?? (detail === "auto" ? autoDepth : detail);
    const v = viewAt(model, fileSlice, { depth, kind, weak, minUsed });
    const edges = depth === 1 ? bundle(v.edges, dm) : v.edges;
    return edges.find((e) => (e.from === a && e.to === b) || (e.from === b && e.to === a)) ?? null;
  };
  const inspect = (e: MEdge) => { setSelKey(null); setEdge(e); showSidebar("details"); };
  const menuView = (tg: MenuTarget): { title: string; sub: string; items: MenuItem[] } | null => {
    if (!model) return null;
    if (tg.type === "link") {
      const A = model.byId.get(tg.a), B = model.byId.get(tg.b);
      if (!A || !B) return null;
      const e = edgeOf(tg.a, tg.b);
      return {
        title: `${shortName(A)} → ${shortName(B)}`,
        sub: e ? n(e.count, "link") : "Link",
        items: [
          { label: "Inspect link", icon: ArrowLeftRight, hidden: !e, run: () => e && inspect(e) },
          { label: "Mark link as wrong", icon: Flag, hidden: !e, run: () => { if (!e) return; if (e.ids.length === 1 && fileSlice) { setFixId(fileSlice.links.id[e.ids[0]]); return; } inspect(e); toast(`This line holds ${e.count} links. Pick one in Details, then mark it as wrong.`); } },
          { label: `Go to source · ${shortName(A)}`, icon: LogOut, run: () => selectId(tg.a) },
          { label: `Go to target · ${shortName(B)}`, icon: LogIn, run: () => selectId(tg.b) },
        ],
      };
    }
    const x = model.byId.get(tg.id);
    if (!x) return null;
    const ws0 = x.kind === "workspace", isPinned = pins.has(x.id);
    return {
      title: shortName(x),
      sub: x.kind === "service" ? "Service" : x.kind === "module" ? "Module" : x.kind === "file" ? "File" : "Workspace",
      items: [
        { label: isPinned ? "Unpin" : "Pin", icon: isPinned ? StarOff : Star, hint: "P", key: "p", hidden: ws0, run: () => toast(togglePin(x.id) ? `Pinned ${shortName(x)}` : `Unpinned ${shortName(x)}`) },
        { label: "Open focus view", icon: Orbit, hidden: ws0 || focusId === x.id, run: () => openEgo(x.id) },
        { label: "Show details", icon: PanelRight, run: () => selectId(x.id) },
        { label: "Ask about this", icon: MessageSquare, run: () => askAbout(x.id) },
        { label: "What breaks if this changes", icon: TriangleAlert, hidden: ws0, run: () => askAbout(x.id, `/impact @${shortName(x)} `) },
        { label: "Trace on the map", icon: Route, hidden: ws0, run: () => { location.hash = `trace=${encodeURIComponent(x.id)}`; } },
        { label: "Copy path", icon: Copy, hidden: ws0, run: () => void copyPath(x.path) },
      ],
    };
  };
  const mv = menu ? menuView(menu.target) : null;

  // ---------- FE-17: the link and the exports ----------
  const shareState: ViewState = {
    t: day || undefined, commit: sha || undefined, lod: gl ? glLevel : detail === "auto" ? undefined : LOD[detail], focus: focusId ?? sel?.id, trace: trace?.id,
    cmp: cmp ? { a: Math.round(cmp.a), b: Math.round(cmp.b) } : undefined,
    kinds: kind !== "all" ? [kind as NonNullable<ViewState["kinds"]>[number]] : undefined, minc: weak ? 0 : undefined,
    view: show === "table" ? "table" : side && cmp ? "side" : undefined, q: filter.trim() || undefined, mode: lm !== "network" ? lm : undefined,
  };
  const link = toLink(current?.name ?? "", "/", shareState);
  const paneReason = show !== "map" || lost ? "Switch to the map to export it." : side && cmp ? "Export one pane at a time: pick Overlay first." : null;
  const pngReason = paneReason ?? (gl && !glLevels ? "The map is still loading." : !gl && !model ? "The map is still loading." : null);
  const svgReason = paneReason ?? (gl
    ? (size > MAX_SVG_ELEMENTS ? `This view has ${fmtNum(size)} elements. SVG export stops at ${fmtNum(MAX_SVG_ELEMENTS)}. Export a PNG, or narrow the view.` : "This map is drawn in WebGL, which has no SVG. Export a PNG.")
    : !model ? "The map is still loading." : null);
  const stamp = day || localDay(new Date(today));
  const savePng = async () => {
    let blob: Blob;
    if (gl) blob = await glExport.png!();
    else {
      const el = document.querySelector<SVGSVGElement>("svg.lm-svg")!;
      const r = el.getBoundingClientRect();
      blob = await pngFromSvg(svgFile(el), Math.round(r.width) || 1200, Math.round(r.height) || 800);
    }
    const name = fileName(current?.name ?? "", "png", stamp);
    download(blob, name);
    toast(`Saved ${name}`);
  };
  const saveSvg = async () => {
    const el = document.querySelector<SVGSVGElement>("svg.lm-svg");
    if (!el) throw new Error("There is no drawn map to save.");
    if (svgElements(el) > MAX_SVG_ELEMENTS) throw new Error(`The view has more than ${fmtNum(MAX_SVG_ELEMENTS)} elements. Zoom to a coarser detail, or export a PNG.`);
    const name = fileName(current?.name ?? "", "svg", stamp);
    download(new Blob([svgFile(el)], { type: "image/svg+xml" }), name);
    toast(`Saved ${name}`);
  };

  const shownDepth = cnt?.depth ?? autoDepth;
  const counts = levelSlice
    ? gl
      ? `${n(levelVis.nodes.length, NOUN[glLevel].one)} · ${n(levelVis.links.length, glLevel !== "file" ? "link" : "import link")}`
      : show === "table" ? `${n(levelVis.nodes.length, "file")} · ${n(levelVis.links.length, "import link")}` : `${n(cnt?.shown ?? 0, NOUN[LOD[shownDepth]].one)} · ${n(levelVis.links.length, "import link")}`
    : "";
  const earlier = cmp ? fmtDate(Math.min(cmp.a, cmp.b), "dmy") : "", later = cmp ? fmtDate(Math.max(cmp.a, cmp.b), "dmy") : "";
  const filtersOn = (kind !== "all" ? 1 : 0) + (minUsed > 0 ? 1 : 0);
  const resetFilters = () => { setKind("all"); setMinUsed(0); };
  const weakCount = useMemo(() => (fileSlice ? fileSlice.links.score.filter((x) => x < HIDDEN_BELOW).length : 0), [fileSlice]);
  const opening = { header: !!current, services: !!structure && !svcList.loading, layout: !!model && !!layouts, history: !commitRes.loading };
  const pane = (only: "a" | "b" | null, label: string) => (model && fileSlice && layouts && (
    <ModeMap key={only ?? "one"} model={model} slice={fileSlice} layouts={layouts} dm={dm} mode={lm} detail={detail} onDepth={setAutoDepth}
      scope={scope} kind={kind} weak={weak} minUsed={minUsed} diff={cA ? { node: cA.node, link: cA.link } : undefined} only={only}
      highlight={highlight} group={group === "domain"} recent={recentFile} gone={goneFile} focusId={focusId} selId={sel?.id ?? null} edgeSel={edge?.key ?? null} pinned={pins}
      onSelect={(id) => (model.byId.get(id)?.kind === "workspace" ? clearSel() : selectId(id, { fly: false }))} onOpen={openFocus} onEdge={inspect} onMenu={openMenu}
      onCounts={only === "b" ? undefined : setCnt} camera={side && cA ? shared : undefined} ctl={only === "b" ? undefined : ctl} fly={fly} label={label} />
  ));

  let body: ReactNode;
  if (g.error) body = <MapFailed error={g.error} workspace={current?.name ?? ""} onRetry={() => bump(ws ?? "")} />;
  else if (!current && !wsLoading) body = <div className="lm-msg"><b>No workspace yet</b><p>Index a repository with cartoline index, then reload.</p></div>;
  else if (!s && !gl) body = <MapOpening name={current?.name ?? ""} steps={{ ...opening, counts: { services: structure?.services.length, files: current?.files } }} />;
  else if (show === "table" || lost) {
    body = !levelSlice ? <MapOpening name={current?.name ?? ""} steps={opening} /> : <TableView s={levelSlice} shown={levelVis} deg={levelDeg} sel={gl ? (selLevel === glLevel ? selI : null) : selI} onOpen={open}
      noun={gl ? NOUN[glLevel] : NOUN.file} diff={levelDiff} />;
  } else if (gl) {
    body = (
      <div className={side && cmp ? "lm-side" : "lm-one"} aria-busy={!glLevels}>
        {!glLevels && <div className="lm-msg lm-over">Loading the map…</div>}
        {(side && cmp ? (["a", "b"] as const) : [null]).map((p) => (
          <WebGLMap key={p ?? "one"} levels={p && glDrawn ? onlySide(glDrawn, p === "a" ? "earlier" : "later") : glDrawn} L={glL} hue={hueOf} trace={traceSet}
            mode={lm} alt={glAlt} dm={dm} group={group === "domain"} recentOn={recentOn} weak={weak}
            // a click selects where the pointer is; only search, pins, links and the panels fly the camera
            sel={sel} onSelect={(x) => { if (x) selectId(x.id, { fly: false }); else clearSel(); }} onLevel={setGlLevel} focus={fly} onLost={setLost} camera={camHolder} exporter={glExport} flyLevel={flyLevel}
            ctl={p === "b" ? undefined : ctl} armed={!focusId} onOpen={(id) => openEgo(id)}
            onHover={setGlHover} onEdge={(id, lv) => { if (lv === "file") { setSelKey(null); setGlLink(id); showSidebar("details"); } }}
            onMenu={(id, _lv, pt) => openMenu({ type: "node", id }, pt, document.body)}
            onOpenGroup={(id) => selectId(id)} />
        ))}
        {/* the focus view opens over the live canvas, which stays mounted (sigma cannot take a zero-size box), so
            Back or Escape returns to the exact camera */}
        {focusId && model?.byId.has(focusId) && fileSlice && layouts && <div className="lm-gl-focus">{pane(null, "")}</div>}
      </div>
    );
  } else if (!s) body = <MapOpening name={current?.name ?? ""} steps={opening} />;
  else if (!model || !layouts) body = <MapOpening name={current?.name ?? ""} steps={opening} />;
  else if (s.nodes.id.length === 0 && !cA) body = <div className="lm-msg"><b>No files at this date</b><p>The history starts later. Pick a later date, or Now.</p></div>;
  else if (side && cA) {
    body = (
      <div className="lm-side">
        <figure><figcaption>{earlier}</figcaption>{pane("a", `${earlier}. `)}</figure>
        <figure><figcaption>{later}</figcaption>{pane("b", `${later}. `)}</figure>
      </div>
    );
  } else body = pane(null, cA ? `Compare ${earlier} with ${later}. ` : "");

  // ---------- the right-hand panel (board 03): a line, a node, or the workspace ----------
  const busiest = useMemo(() => [...fanNow].filter(([id]) => nowModel?.byId.get(id)?.kind === "service").sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0])).slice(0, 5).map(([id, f]) => ({ id, fanin: f })), [fanNow, nowModel]);
  const detailsPanel = !ws ? null : glLink ? (
    <LinkInspector ws={ws} id={glLink} at={at} name={nameOf} dateOf={dateOf} onBack={() => setGlLink(null)} onOpen={(id) => { setGlLink(null); selectId(id); }} />
  ) : edge && model && fileSlice ? (
    <EdgePanel ws={ws} at={at} edge={edge} slice={fileSlice} model={model} name={nameOf} dateOf={dateOf} onClose={() => setEdge(null)} onOpenId={(id) => selectId(id)} />
  ) : s && selSlice && selI !== null ? (
    <Details ref={panel} ws={ws} at={at} s={selSlice} i={selI} name={nameOf} dateOf={dateOf}
      onPick={(i) => select(i, selLevel)} onOpenId={(id) => selectId(id)} onTrace={(id) => void traceFrom(id)}
      onFocusView={sel && focusId !== sel.id && model?.byId.has(sel.id) ? (id) => openEgo(id) : undefined}
      onJump={(h) => pickCommit(h)} onClose={() => { clearSel(); back$.current?.focus(); }}
      onCode={(id) => openCode({ kind: "code", node: id })}
      onDiff={(id, at2) => openCode({ kind: "diff", node: id, dsha: at2 })}
      onView={(id, at2) => { pickCommit(at2); openCode({ kind: "code", node: id }); }} />
  ) : model ? (
    <WorkspacePanel ws={ws} name={current?.name ?? ""} at={at} t={t} model={model} dm={dm} busiest={busiest} services={model.nodes.filter((x) => x.kind === "service" && x.files > 0).length} onPick={(id) => selectId(id)} />
  ) : <p className="lm-none" aria-busy="true">Loading the workspace…</p>;

  const noMatch = !gl && show === "map" && !!model && !!s && s.nodes.id.length > 0 && cnt !== null && cnt.shown === 0 && filtersOn > 0;
  const modeKeys = (e: ReactKey<HTMLDivElement>) => {
    const k = e.key === "ArrowRight" || e.key === "ArrowDown" ? 1 : e.key === "ArrowLeft" || e.key === "ArrowUp" ? -1 : 0;
    if (!k) return;
    e.preventDefault();
    const next = MODES[(MODES.findIndex((x) => x.id === lm) + k + MODES.length) % MODES.length];
    setLm(next.id);
    requestAnimationFrame(() => document.getElementById(`lm-mode-${next.id}`)?.focus());
  };

  return (
    <div className="sh-frame">
      <AppShell onPick={(_id, _k, h) => pickFound(h)} extra={
        <details className="pins">
          <summary aria-label={`${pins.size} pinned`}><Star size={15} fill="var(--accent)" stroke="var(--accent)" aria-hidden /> {pins.size}<span className="pins-word"> pinned</span></summary>
          <div className="pins-menu">
            {pins.size ? [...pins].filter((id) => model?.byId.has(id)).map((id) => {
              const x = model!.byId.get(id)!;
              return (
                <div key={id} className="map-pin-row">
                  <button type="button" title={x.path} onClick={(e) => { openFocus(id); (e.currentTarget.closest("details") as HTMLDetailsElement).open = false; }}>
                    <i style={{ ["--c" as string]: x.service ? tintCss(dm.tintOf(x.service)) : "var(--steel)" }} aria-hidden />{shortName(x)}
                  </button>
                  <button type="button" className="map-unpin" aria-label={`Unpin ${shortName(x)}`} title="Unpin" onClick={() => { togglePin(id); toast(`Unpinned ${shortName(x)}`); }}><X size={14} aria-hidden /></button>
                </div>
              );
            }) : <p>Right-click a node and choose Pin, or select it and press P.</p>}
          </div>
        </details>
      } />
      <div className="sh-body">
        <AddedHint />
        <div className="lm">
          <div className="lm-bar">
            {back && <Link className="lm-chip" href={back}><ChevronLeft size={14} aria-hidden />Back to {backLabel(back)}</Link>}
            {focusId && model?.byId.get(focusId) && <button type="button" className="lm-chip is-acc" onClick={() => setFocusId(null)}><ChevronLeft size={14} aria-hidden />Back to the map · {shortName(model.byId.get(focusId)!)}</button>}
            <label className="lm-at">
              <span>At</span>
              <input type="date" value={day} max={localDay(new Date(today))} onChange={(e) => { setDay(e.target.value); setKnob(null); setSha(""); }} aria-describedby="lm-at-note" />
            </label>
            <button type="button" className="btn" disabled={!day && !sha} onClick={() => { setDay(""); setKnob(null); setSha(""); }}>Now</button>
            <label className="lm-at">
              <span>Filter</span>
              <input type="search" value={filter} onChange={(e) => setFilter(e.target.value)} placeholder="Part of a path" />
            </label>
            <div className="lm-seg" role="tablist" aria-label="Map mode" onKeyDown={modeKeys}>
              {MODES.map((x, i) => (
                <button key={x.id} id={`lm-mode-${x.id}`} type="button" role="tab" aria-selected={lm === x.id} tabIndex={lm === x.id ? 0 : -1} aria-keyshortcuts={String(i + 1)}
                  title={`${x.label} (${i + 1})`} onClick={() => { setLm(x.id); setShow("map"); }}>{x.label}</button>
              ))}
            </div>
            <label className="lm-at">
              <span>Detail</span>
              <select value={gl ? glLevel : detail === "auto" ? "auto" : LOD[detail]} aria-label="Level of detail"
                onChange={(e) => {
                  const v = e.target.value;
                  if (gl) { const lv = (v === "auto" ? "service" : v) as Level; setGlLevel(lv); setFlyLevel((f) => ({ level: lv, n: f.n + 1 })); return; }
                  setDetail(v === "auto" ? "auto" : DEPTH[v as Level]);
                }}>
                {!gl && <option value="auto">Auto, from zoom</option>}
                <option value="service">Services</option><option value="module">Modules</option><option value="file">Files</option>
              </select>
            </label>
            <label className="lm-at">
              <span>Group by</span>
              <select value={group} aria-label="Group by" onChange={(e) => setGroup(e.target.value as "domain" | "none")}>
                <option value="domain">Domain</option><option value="none">None</option>
              </select>
            </label>
            <button type="button" className="lm-chip" aria-pressed={recentOn} disabled={!!cmp} title="Light links added in the 30 days up to the date shown" onClick={() => setRecentOn((v) => !v)}>
              {recentOn && !cmp && <i className="lm-recent-dot" aria-hidden />}Last 30 days
            </button>
            <details className="lm-filters">
              <summary><ListFilter size={14} aria-hidden />Filters{filtersOn > 0 && <b>{filtersOn}</b>}</summary>
              <div className="lm-filters-pop" role="group" aria-label="Filters">
                <label>Link type
                  <select value={kind} onChange={(e) => setKind(e.target.value)}>{LINK_KINDS.map(([v, l]) => <option key={v} value={v}>{l}</option>)}</select>
                </label>
                <label>Used by at least
                  <select value={minUsed} onChange={(e) => setMinUsed(+e.target.value)}>{MIN_USED.map((v) => <option key={v} value={v}>{v === 0 ? "Any" : `${v} link${v === 1 ? "" : "s"}`}</option>)}</select>
                </label>
                <button type="button" className="btn" disabled={filtersOn === 0} onClick={resetFilters}>Reset filters</button>
              </div>
            </details>
            <div className="lm-seg" role="group" aria-label="Show as">
              <button type="button" aria-pressed={show === "map"} onClick={() => setShow("map")}>Map</button>
              <button type="button" aria-pressed={show === "table"} onClick={() => setShow("table")} aria-keyshortcuts="v">Table</button>
            </div>
            {cmp && (
              <div className="lm-seg" role="group" aria-label="Compare as">
                <button type="button" aria-pressed={!side} onClick={() => setSide(false)}>Overlay</button>
                <button type="button" aria-pressed={side} onClick={() => setSide(true)}>Side by side</button>
              </div>
            )}
            {trace && <button type="button" className="lm-chip is-acc" onClick={() => setTrace(null)}>Tracing {nameOf(trace.id).split("/").pop()} · {trace.nodes.size} reached<X size={13} aria-label="Clear trace" /></button>}
            {answer && !trace && <button type="button" className="lm-chip is-acc" onClick={() => setAnswer(null)}>Answer lit on the map<X size={13} aria-label="Clear the lit answer" /></button>}
            {ws && <CorrectionList ws={ws} />}
            {ws && <ShareBar link={link} png={{ reason: pngReason, save: savePng }} svg={{ reason: svgReason, save: saveSvg }} />}
            {gl && <span className="lm-chip">{NOUN[glLevel].one[0].toUpperCase() + NOUN[glLevel].one.slice(1)} level</span>}
            <span id="lm-at-note" className="lm-note" aria-live="polite">
              {s && !g.error ? <>{counts}{cmp ? <> · comparing {earlier} with {later}</> : s.at && <> · at commit <code>{s.at.sha.slice(0, 7)}</code></>}</> : null}
              {(g.loading || (cmp && gB.loading)) && <> · Loading…</>}
            </span>
          </div>
          <div className="lm-main">
            {model && !g.error && <Rail model={model} dm={dm} now={railNow} then={railThen} scopeId={scopeId} pinned={pins} open={railOpen} onToggle={toggleRail} onPick={railPick} onMenu={openMenu} />}
            <div className="lm-canvas" id="map">
              {body}
              {noMatch && (
                <div className="lm-nomatch" role="status">
                  <SearchX size={22} aria-hidden />
                  <b>Nothing matches these filters</b>
                  <p>{kind !== "all" ? `${LINK_KINDS.find(([v]) => v === kind)?.[1]} only` : ""}{kind !== "all" && minUsed > 0 ? ", " : ""}{minUsed > 0 ? `used by at least ${minUsed}` : ""} leaves no {NOUN[LOD[shownDepth]].many} at this detail.</p>
                  <button type="button" className="btn primary" onClick={resetFilters}>Apply fixes</button>
                </div>
              )}
              {show === "map" && model && !g.error && <Legend compare={!!cmp} recent={recentOn} weak={weak} weakCount={weakCount} onWeak={setWeak} dm={dm} />}
              {gl && glHover && glLevels && <GLCard h={glHover} levels={glLevels} name={nameOf} />}
              {lost && show === "map" && <p className="lm-lost" role="status">The graphics context was lost, so the map shows as a table until it comes back.</p>}
              {ws && codeT && (
                <CodeOverlay ws={ws} target={codeT} path={codePath} at={at} sha={sha} onChange={openCode} onJump={jumpTo} />
              )}
            </div>
            <Sidebar
              details={detailsPanel}
              ask={<AskDocked t={today} answer={answer} onAnswer={setAnswer} onOpen={(id) => selectId(id)} onCitation={(id) => { selectId(id); showSidebar("details"); }} context={sel?.id} initialQuestion={askQ} />} />
          </div>
          {ws && (
            <div className="lm-time">
              <Timeline ws={ws} commits={commits} t={Math.min(t, today)} today={today} onPick={pickCommit}
                compare={cmp} onCompare={setCmp} repoHue={(_, i) => `var(${token(i)})`} />
            </div>
          )}
        </div>
      </div>
      {fixId && ws && <CorrectLink ws={ws} id={fixId} at={at} onClose={() => setFixId(null)} />}
      {menu && mv && <NodeMenu req={menu} title={mv.title} sub={mv.sub} items={mv.items} onClose={() => setMenu(null)} />}
    </div>
  );
}

/** A slice's id -> index and weighted in and out counts, built once per slice: a hover card reads them in O(1) instead
 * of scanning 100k links on every pointer move. */
const degCache = new WeakMap<GraphSlice, { at: Map<string, number>; into: Float64Array; out: Float64Array }>();
function degOf(s: GraphSlice) {
  let d = degCache.get(s);
  if (!d) {
    const N = s.nodes.id.length, into = new Float64Array(N), out = new Float64Array(N);
    for (let j = 0; j < s.links.from.length; j++) { into[s.links.to[j]] += s.links.weight[j]; out[s.links.from[j]] += s.links.weight[j]; }
    d = { at: new Map(s.nodes.id.map((id, i) => [id, i] as const)), into, out };
    degCache.set(s, d);
  }
  return d;
}

/** Beyond labels, on the WebGL map: what the node or the line under the pointer is (board 03's hover card). */
function GLCard({ h, levels, name }: { h: GLHover; levels: Record<Level, GLLevel>; name: (id: string) => string }) {
  const s = levels[h.level].slice;
  const style = { position: "fixed" as const, left: Math.min(h.x + 14, window.innerWidth - 220), top: Math.min(h.y + 14, window.innerHeight - 120) };
  // a bundle: the links between two groups, drawn as one line until the camera zooms past its split
  if (h.bundle) {
    return (
      <div className="mm-card" style={style} role="tooltip">
        <b>{n(h.bundle.count, "link")} between {name(h.bundle.a).split("/").pop()} and {name(h.bundle.b).split("/").pop()}</b>
        <span>{h.bundle.over ? "Over the map's line budget. Hover a node to see its neighbours." : h.id.startsWith("lod:") ? <><i>Click</i> or zoom in to see each link.</> : "Grouped by domain."}</span>
      </div>
    );
  }
  if (h.kind === "node") {
    const d = degOf(s), i = d.at.get(h.id) ?? -1;
    if (i < 0) return null;
    const into = d.into[i], out = d.out[i];
    return (
      <div className="mm-card" style={style} role="tooltip">
        <b>{s.nodes.name[i]}</b>
        <span>{s.nodes.kind[i]} · {n(into, "link")} in, {out} out</span>
        {h.lit && <span>Lighting {fmtNum(h.lit.shown)} of its {n(h.lit.total, "link")}.</span>}
        <span><i>Click</i> to select. <i>Right-click</i> for more.</span>
      </div>
    );
  }
  const j = s.links.id.indexOf(h.id);
  if (j < 0) return null;
  return (
    <div className="mm-card" style={style} role="tooltip">
      <b>{s.nodes.name[s.links.from[j]]} → {s.nodes.name[s.links.to[j]]}</b>
      <span>{s.links.kind[j]} · {s.links.level[j]}{s.links.weight[j] > 1 ? ` · ${n(s.links.weight[j], "link")}` : ""}</span>
      {h.level === "file" && <span><i>Click</i> to see why this link exists.</span>}
    </div>
  );
}

/** A compare's levels cut to one side: the earlier pane drops what was added, the later what was removed. */
function onlySide(levels: Record<Level, GLLevel>, which: "earlier" | "later"): Record<Level, GLLevel> {
  const drop: DiffState = which === "earlier" ? "added" : "removed";
  const out = {} as Record<Level, GLLevel>;
  for (const lv of ["service", "module", "file"] as Level[]) {
    const x = levels[lv];
    out[lv] = x.diff ? { ...x, diff: undefined, hide: x.diff.node.map((d, i) => d === drop || !!x.hide?.[i]) } : x;
  }
  return out;
}
