// Thin client for the local Sudoku bank.
// Grids and steps come from the API. This file does not solve a puzzle.

const NO_STEPS = "No solving steps are stored for this puzzle.";

const state = {
  status: null,
  puzzles: [],
  total: 0,
  limit: 24,
  offset: 0,
  selectedId: null,
  detail: null,
  stepCursor: 0,
  showNotes: true,
  announcedState: null,
  announcedStored: null,
  rescanUpdated: 0,
  fetchError: false,
  page: "puzzles",
  stats: null,
  statsClass: null,
  statsPuzzles: [],
  statsTotal: 0,
  statsLimit: 100,
  statsOffset: 0,
};

const CLASS_PAGE = 100;

const $ = (id) => document.getElementById(id);
const cluesInput = $("clues");
const minimalInput = $("minimal");
const seedInput = $("seed");
const startButton = $("start");
const stopButton = $("stop");
const list = $("puzzle-list");
const listMeta = $("list-meta");
const pager = $("pager");
const detailBody = $("detail-body");
const placeholder = $("detail-placeholder");
const backButton = $("back");
let defaultsApplied = false;
let pollBusy = false;
let classRequest = 0;

function el(tag, attrs, children) {
  const node = document.createElement(tag);
  if (attrs) {
    for (const [key, value] of Object.entries(attrs)) {
      if (value != null) node.setAttribute(key, value);
    }
  }
  for (const child of children || []) {
    node.append(child instanceof Node ? child : document.createTextNode(String(child)));
  }
  return node;
}

async function api(path, options) {
  const response = await fetch(path, options);
  const text = await response.text();
  let data = null;
  if (text) {
    try {
      data = JSON.parse(text);
    } catch (error) {
      data = null;
    }
  }
  if (!response.ok) {
    const message = data && data.error ? data.error : text || response.statusText;
    const error = new Error(message);
    error.payload = data;
    throw error;
  }
  return data;
}

function setNotice(message, isError) {
  state.fetchError = false;
  const notice = $("notice");
  notice.textContent = message || "";
  notice.classList.toggle("error", Boolean(isError) && Boolean(message));
}

function noteFetchProblem() {
  if (state.status) return;
  state.fetchError = true;
  const notice = $("notice");
  notice.textContent = "The page could not reach the local server. It will retry.";
  notice.classList.add("error");
}

function clearFetchProblem() {
  if (!state.fetchError) return;
  state.fetchError = false;
  const notice = $("notice");
  notice.textContent = "";
  notice.classList.remove("error");
}

function formatSolvability(value) {
  if (value == null || String(value).trim() === "") return "Not stored";
  if (value === "game") return "Usual game skills";
  if (value === "appendix") return "Needs an extra method";
  if (value === "engine_only") return "Computer solver only";
  return formatStored(value);
}

const SKILL_NAMES = {
  full_house: "Full House",
  naked_single: "Naked Single",
  hidden_single: "Hidden Single",
  pointing: "Pointing",
  claiming: "Claiming",
  naked_pair: "Naked Pair",
  hidden_pair: "Hidden Pair",
  naked_triple: "Naked Triple",
  hidden_triple: "Hidden Triple",
  xy_wing: "XY\u2011Wing",
  xyz_wing: "XYZ\u2011Wing",
  naked_quad: "Naked Quad",
  hidden_quad: "Hidden Quad",
  x_wing: "X\u2011Wing",
  w_wing: "W\u2011Wing",
  skyscraper: "Skyscraper",
  two_string_kite: "2\u2011String Kite",
  turbot_fish: "Turbot Fish",
  empty_rectangle: "Empty Rectangle",
  wxyz_wing: "WXYZ\u2011Wing",
  finned_x_wing: "Finned X\u2011Wing",
  swordfish: "Swordfish",
  remote_pairs: "Remote Pairs",
  unique_rectangle: "Unique Rectangle",
  finned_swordfish: "Finned Swordfish",
  jellyfish: "Jellyfish",
  hidden_avoidable_rectangle: "Hidden Rectangle",
  bug_plus_one: "BUG+1",
  simple_colors: "Simple Colours",
  multi_colors: "Multi-Colours",
  x_chain: "X-Chain",
  xy_chain: "XY-Chain",
  dlx_csp: "Dancing links (engine)",
};

function skillKey(value) {
  return String(value || "")
    .trim()
    .toLowerCase()
    .replace(/[\s-]+/g, "_");
}

function skillName(value) {
  if (value == null || String(value).trim() === "") return "Not stored";
  const key = skillKey(value);
  return SKILL_NAMES[key] || String(value).trim();
}

function formatSkillList(value) {
  const text = formatStored(value);
  if (text === "Not stored") return text;
  return text
    .split(",")
    .map((part) => skillName(part))
    .join(", ");
}

function formatStored(value) {
  if (value == null || String(value).trim() === "") return "Not stored";
  const text = String(value).trim();
  if (text.startsWith("[")) {
    try {
      const parsed = JSON.parse(text);
      if (Array.isArray(parsed)) return parsed.map((item) => String(item)).join(", ");
    } catch (error) {
      return text;
    }
  }
  return text;
}

function formatTime(value) {
  if (!value) return "Not stored";
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return value;
  const parts = new Intl.DateTimeFormat("en-GB", {
    timeZone: "Asia/Hong_Kong",
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
    hourCycle: "h23",
  }).formatToParts(date);
  const part = (type) => parts.find((item) => item.type === type).value;
  return `${part("year")}-${part("month")}-${part("day")} ${part("hour")}:${part("minute")}:${part("second")}`;
}

function formatCount(value) {
  return value == null ? "—" : String(value);
}

function lineDigits(line) {
  const digits = [];
  for (const char of String(line || "")) {
    if (char === "." || char === "0") digits.push(0);
    else if (char >= "1" && char <= "9") digits.push(Number(char));
  }
  while (digits.length < 81) digits.push(0);
  return digits.slice(0, 81);
}

function boxClass(index) {
  const row = Math.floor(index / 9);
  const col = index % 9;
  const classes = [];
  if (col % 3 === 2 && col !== 8) classes.push("vr");
  if (row % 3 === 2 && row !== 8) classes.push("hb");
  return classes;
}

function noteGrid(mask) {
  const wrap = el("span", { class: "notes" });
  for (let digit = 1; digit <= 9; digit += 1) {
    const on = typeof mask === "number" && (mask & (1 << (digit - 1))) !== 0;
    wrap.append(el("i", null, [on ? String(digit) : ""]));
  }
  return wrap;
}

function drawBoard(digits, options) {
  const classes = ["board"];
  if (options.mini) classes.push("mini");
  if (options.replay) classes.push("replay");
  const board = el("div", { class: classes.join(" "), role: "grid", "aria-label": options.label });
  const given = options.given || [];
  for (let index = 0; index < 81; index += 1) {
    const digit = digits[index] || 0;
    const cellClass = ["cell", ...boxClass(index)];
    if (options.highlight && options.highlight[index]) cellClass.push(options.highlight[index]);
    if (digit && given[index]) cellClass.push("given");
    else if (digit && options.solution) cellClass.push("solved");
    else if (digit && options.replay) cellClass.push("placed");
    const cell = el("span", { class: cellClass.filter(Boolean).join(" "), role: "gridcell" });
    if (digit) {
      cell.append(el("b", null, [String(digit)]));
    } else if (options.notes && options.showNotes && options.notes[index] != null) {
      cell.append(noteGrid(options.notes[index]));
    }
    board.append(cell);
  }
  return board;
}

function filtersAreDefault() {
  return (
    $("clue-min").value === "0" &&
    $("clue-max").value === "81" &&
    !$("created-after").value &&
    !$("created-before").value &&
    $("skills-mode").value === "any" &&
    solvabilityValue() === "any" &&
    $("technique-mode").value === "any"
  );
}

function filterParams() {
  const params = new URLSearchParams();
  params.set("clue_min", $("clue-min").value || "0");
  params.set("clue_max", $("clue-max").value || "81");
  if ($("created-after").value) params.set("created_after", $("created-after").value);
  if ($("created-before").value) params.set("created_before", $("created-before").value);
  const skillsMode = $("skills-mode").value;
  if (skillsMode === "unset") params.set("skills_used", "unset");
  if (skillsMode === "contains" && $("skills-value").value.trim()) {
    params.set("skills_used", $("skills-value").value.trim());
  }
  const solvability = solvabilityValue();
  if (solvability !== "any") params.set("solvability", solvability);
  const techniqueMode = $("technique-mode").value;
  if (techniqueMode === "unset") params.set("hardest_technique", "unset");
  if (techniqueMode === "contains" && $("technique-value").value.trim()) {
    params.set("hardest_technique", $("technique-value").value.trim());
  }
  params.set("limit", String(state.limit));
  params.set("offset", String(state.offset));
  return params;
}

function shownDeduction(step) {
  const reason = (step && step.reason) || {};
  const facts = step && step.facts;
  const fish = step && ["x_wing", "swordfish", "jellyfish", "finned_x_wing", "finned_swordfish"].includes(step.skill_id);
  if (!fish || !facts || !Array.isArray(facts.base_lines) || !Array.isArray(facts.cover_lines)) {
    return reason.deduction || "";
  }
  const digit = facts.digit;
  const baseLines = facts.base_lines.join(", ");
  const coverLines = facts.cover_lines.join(", ");
  if (facts.base === "rows") {
    return `The only cells still open for ${digit} in columns ${coverLines} are in rows ${baseLines}, so ${digit} cannot go in the other cells of those columns.`;
  }
  if (facts.base === "columns") {
    return `The only cells still open for ${digit} in rows ${coverLines} are in columns ${baseLines}, so ${digit} cannot go in the other cells of those rows.`;
  }
  return reason.deduction || "";
}

function solvabilityValue() {
  const picked = document.querySelector('input[name="how-solved"]:checked');
  return picked ? picked.value : "any";
}

function setSolvability(value) {
  const input = document.querySelector(`input[name="how-solved"][value="${value}"]`);
  if (input) input.checked = true;
}

function syncFilterInputs() {
  $("skills-value").disabled = $("skills-mode").value !== "contains";
  $("technique-value").disabled = $("technique-mode").value !== "contains";
}

function renderStatus() {
  const status = state.status;
  if (!status) return;
  if (!defaultsApplied) {
    cluesInput.value = status.clues;
    minimalInput.checked = Boolean(status.minimal);
    if (Number.isInteger(status.run_limit)) $("run-limit").value = status.run_limit;
    defaultsApplied = true;
  }
  const busy = status.state === "running" || status.state === "stopping";
  startButton.disabled = busy;
  stopButton.disabled = status.state === "stopped";
  cluesInput.disabled = busy || minimalInput.checked;
  minimalInput.disabled = busy;
  seedInput.disabled = busy;
  $("run-limit").disabled = busy;
  const labels = { running: "Running", stopping: "Stopping", stopped: "Stopped" };
  const pill = $("pill");
  pill.textContent = labels[status.state] || status.state;
  pill.className = `pill ${status.state || "stopped"}`;
  $("activity").textContent = activityText(status);
  $("stat-attempts").textContent = formatCount(status.attempts);
  $("stat-stored").textContent = formatCount(status.stored);
  $("stat-skipped").textContent = formatCount(status.skipped);
  $("stat-bank").textContent = formatCount(status.bank_count);
  $("database").textContent = status.database ? `Database ${status.database}` : "";
  $("run-seed").textContent = status.seed ? `This run's seed: ${status.seed}` : "";
  const error = $("last-error");
  if (status.last_error) {
    error.hidden = false;
    error.textContent =
      status.errors > 1 ? `${status.last_error} (${status.errors} errors)` : status.last_error;
  } else {
    error.hidden = true;
    error.textContent = "";
  }
  if (status.state !== state.announcedState || status.stored !== state.announcedStored) {
    state.announcedState = status.state;
    state.announcedStored = status.stored;
    $("live").textContent = `${pill.textContent}. ${formatCount(status.stored)} stored this run. ${formatCount(status.bank_count)} in the bank.`;
  }
}

function activityText(status) {
  if (status.state === "stopping") {
    return "Stopping after the current attempt. An unfinished puzzle is not written.";
  }
  if (status.state === "running" && status.activity === "storing") return "Writing the puzzle into the bank.";
  if (status.state === "running") {
    if (status.run_limit === 0) {
      return "Generating an attempt. This run continues until Stop.";
    }
    return `Generating an attempt. This run stops after ${status.run_limit}.`;
  }
  if (status.stopped_by === "limit") {
    return `Stopped after ${status.attempts} attempts, the maximum for this run.`;
  }
  if (status.attempts > 0) return "Stopped. Start again to keep filling the bank.";
  return "Stopped.";
}

async function refreshStatus() {
  state.status = await api("/api/status");
  renderStatus();
}

function showPage(page) {
  state.page = page === "statistics" ? "statistics" : "puzzles";
  const statistics = state.page === "statistics";
  $("workspace").hidden = statistics;
  $("stats-pane").hidden = !statistics;
  $("tab-puzzles").setAttribute("aria-selected", statistics ? "false" : "true");
  $("tab-stats").setAttribute("aria-selected", statistics ? "true" : "false");
  if (statistics) loadStatistics();
}

function showStatsError(message) {
  const error = $("stats-error");
  error.hidden = !message;
  error.textContent = message || "";
}

function formatShare(count, total) {
  if (!total) return "0%";
  const value = Math.round((count / total) * 1000) / 10;
  return Number.isInteger(value) ? `${value}%` : `${value.toFixed(1)}%`;
}

function statRow(label, count, total, kind, classId) {
  const classes = [];
  if (kind) classes.push(kind);
  if (count === 0 && kind !== "total") classes.push("zero");
  const open = Boolean(classId && state.statsClass && state.statsClass.id === classId);
  if (open) classes.push("open");
  const cells = [
    el("th", { scope: "row" }, [label]),
    el("td", { class: "num" }, [String(count)]),
    el("td", { class: "num" }, [formatShare(count, total)]),
  ];
  if (classId) {
    const button = el(
      "button",
      {
        type: "button",
        class: open ? "list selected" : "list",
        id: `class-list-${classId}`,
        "aria-pressed": open ? "true" : "false",
        "aria-label": `List ${label}`,
      },
      ["List"],
    );
    button.addEventListener("click", () => openClassList(classId, label));
    cells.push(el("td", { class: "list-cell" }, [button]));
  } else {
    cells.push(el("td"));
  }
  return el("tr", { class: classes.join(" ") || null }, cells);
}

function renderStats() {
  const data = state.stats;
  showStatsError("");
  const body = $("stats-body");
  body.replaceChildren();
  if (!data) return;
  const total = Number(data.total) || 0;
  const techniques = Array.isArray(data.techniques) ? data.techniques : [];
  const unsolved = Number(data.unsolved_by_skills) || 0;
  const notStored = Number(data.not_stored) || 0;
  $("stats-summary").textContent =
    total === 1
      ? "1 puzzle in the bank. Hardest technique, Existing skills cannot finish, and Not stored add up to that puzzle."
      : `${total} puzzles in the bank. Hardest technique, Existing skills cannot finish, and Not stored add up to that total.`;
  const table = el("table", { class: "stat-table" });
  table.append(
    el("thead", null, [
      el("tr", null, [
        el("th", { scope: "col" }, ["Hardest technique"]),
        el("th", { scope: "col", class: "num" }, ["Puzzles"]),
        el("th", { scope: "col", class: "num" }, ["Share"]),
        el("th", { scope: "col" }, ["List"]),
      ]),
    ]),
  );
  const rows = el("tbody");
  for (const row of techniques) {
    rows.append(statRow(skillName(row.skill_id), Number(row.count) || 0, total, "", row.skill_id));
  }
  rows.append(statRow("Existing skills cannot finish", unsolved, total, "extra", "unsolved_by_skills"));
  rows.append(statRow("Not stored", notStored, total, "", "not_stored"));
  rows.append(statRow("Total", total, total, "total"));
  table.append(rows);
  body.append(table);
}

async function refreshStats() {
  state.stats = await api("/api/stats");
  renderStats();
}

async function loadStatistics() {
  try {
    await refreshStats();
  } catch (error) {
    showStatsError(error.message);
    return;
  }
  if (!state.statsClass) return;
  try {
    await refreshClassList();
  } catch (error) {
    showClassError(error.message);
  }
}

function showClassError(message) {
  const error = $("stats-list-error");
  error.hidden = !message;
  error.textContent = message || "";
}

function openClassList(id, label) {
  if (state.statsClass && state.statsClass.id === id) {
    closeClassList();
    return;
  }
  state.statsClass = { id, label };
  state.statsOffset = 0;
  state.statsPuzzles = [];
  state.statsTotal = 0;
  $("stats-list-heading").textContent = label;
  $("stats-list-meta").textContent = "";
  $("stats-list-body").replaceChildren();
  $("stats-list-pager").replaceChildren();
  $("stats-list").hidden = false;
  showClassError("");
  renderStats();
  refreshClassList()
    .then(() => {
      const section = $("stats-list");
      if (!section.hidden) section.scrollIntoView({ block: "nearest" });
    })
    .catch((error) => showClassError(error.message));
}

function closeClassList() {
  classRequest += 1;
  state.statsClass = null;
  state.statsPuzzles = [];
  state.statsTotal = 0;
  state.statsOffset = 0;
  $("stats-list").hidden = true;
  showClassError("");
  renderStats();
}

async function refreshClassList() {
  const request = ++classRequest;
  const klass = state.statsClass;
  const section = $("stats-list");
  if (!klass) {
    section.hidden = true;
    return;
  }
  section.hidden = false;
  $("stats-list-heading").textContent = klass.label;
  showClassError("");
  const params = new URLSearchParams();
  params.set("classification", klass.id);
  params.set("limit", String(CLASS_PAGE));
  params.set("offset", String(state.statsOffset));
  const data = await api(`/api/puzzles?${params.toString()}`);
  if (request !== classRequest) return;
  if (!state.statsClass || state.statsClass.id !== klass.id) return;
  state.statsPuzzles = data.puzzles || [];
  state.statsTotal = Number(data.total) || 0;
  state.statsLimit = data.limit || CLASS_PAGE;
  state.statsOffset = Number(data.offset) || 0;
  const count = state.statsTotal;
  $("stats-list-meta").textContent =
    count === 1 ? "Newest first · 1 puzzle" : `Newest first · ${count} puzzles`;
  renderClassCards();
  renderClassPager();
}

function renderClassCards() {
  const body = $("stats-list-body");
  body.replaceChildren();
  if (state.statsPuzzles.length === 0) {
    const message =
      state.statsTotal === 0 ? "No puzzles in this class." : "No puzzles on this page.";
    body.append(el("p", { class: "empty" }, [message]));
    return;
  }
  for (const puzzle of state.statsPuzzles) body.append(puzzleCard(puzzle));
}

function renderClassPager() {
  const pager = $("stats-list-pager");
  pager.replaceChildren();
  const from = state.statsTotal === 0 ? 0 : state.statsOffset + 1;
  const to = Math.min(state.statsOffset + state.statsPuzzles.length, state.statsTotal);
  pager.append(el("p", null, [`${from}–${to} of ${state.statsTotal}`]));
  const prev = el("button", { type: "button" }, ["Previous"]);
  prev.disabled = state.statsOffset <= 0;
  prev.addEventListener("click", () => {
    state.statsOffset = Math.max(0, state.statsOffset - state.statsLimit);
    refreshClassList().catch((error) => showClassError(error.message));
  });
  const next = el("button", { type: "button" }, ["Next"]);
  next.disabled = state.statsOffset + state.statsLimit >= state.statsTotal;
  next.addEventListener("click", () => {
    state.statsOffset += state.statsLimit;
    refreshClassList().catch((error) => showClassError(error.message));
  });
  pager.append(prev, next);
}

async function refreshList() {
  const data = await api(`/api/puzzles?${filterParams().toString()}`);
  state.puzzles = data.puzzles || [];
  state.total = data.total || 0;
  state.techniqueUnavailable = Boolean(data.technique_unavailable);
  state.limit = data.limit || state.limit;
  state.offset = data.offset || 0;
  listMeta.textContent =
    state.total === 1 ? "Newest first · 1 puzzle" : `Newest first · ${state.total} puzzles`;
  renderList();
  renderPager();
}

function renderList() {
  list.replaceChildren();
  if (state.puzzles.length === 0) {
    let message = "No puzzles match these filters.";
    if (state.total === 0 && filtersAreDefault()) {
      message = "No puzzles stored yet. Start generation to fill the bank.";
    } else if (state.techniqueUnavailable) {
      message = "No puzzle has a hardest technique saved yet, so this filter matches nothing.";
    }
    list.append(el("p", { class: "empty" }, [message]));
    return;
  }
  for (const puzzle of state.puzzles) list.append(puzzleCard(puzzle));
}

function puzzleCard(puzzle) {
  const selected =
    puzzle.puzzle_id === state.selectedId ||
    (state.selectedId &&
      state.selectedId.length < 64 &&
      puzzle.puzzle_id.startsWith(state.selectedId));
  const card = el("button", {
    type: "button",
    class: selected ? "card selected" : "card",
  });
  card.append(drawBoard(lineDigits(puzzle.givens), { mini: true, label: "Givens preview" }));
  const text = el("span", null, []);
  text.append(el("h3", null, [puzzle.puzzle_id.slice(0, 12)]));
  const steps =
    puzzle.step_count > 0
      ? `${puzzle.step_count} step${puzzle.step_count === 1 ? "" : "s"}`
      : "No steps";
  text.append(el("p", null, [`${puzzle.clue_count} clues · ${formatTime(puzzle.created_at)}`]));
  text.append(el("p", null, [`Skills: ${formatSkillList(puzzle.skills_used)}`]));
  text.append(el("p", null, [`How solved: ${formatSolvability(puzzle.solvability)}`]));
  text.append(el("p", null, [`Technique: ${skillName(puzzle.hardest_technique)} · ${steps}`]));
  card.append(text);
  card.addEventListener("click", () => openPuzzle(puzzle.puzzle_id));
  return card;
}

function renderPager() {
  pager.replaceChildren();
  const from = state.total === 0 ? 0 : state.offset + 1;
  const to = Math.min(state.offset + state.puzzles.length, state.total);
  pager.append(el("p", null, [`${from}–${to} of ${state.total}`]));
  const prev = el("button", { type: "button" }, ["Previous"]);
  prev.disabled = state.offset <= 0;
  prev.addEventListener("click", () => {
    state.offset = Math.max(0, state.offset - state.limit);
    refreshList().catch((error) => setNotice(error.message, true));
  });
  const next = el("button", { type: "button" }, ["Next"]);
  next.disabled = state.offset + state.limit >= state.total;
  next.addEventListener("click", () => {
    state.offset += state.limit;
    refreshList().catch((error) => setNotice(error.message, true));
  });
  pager.append(prev, next);
}

function normalizePuzzleId(raw) {
  let text = String(raw || "").trim();
  const hashAt = text.indexOf("#");
  if (/^https?:/i.test(text) && hashAt !== -1) text = text.slice(hashAt);
  let previous = "";
  while (text !== previous) {
    previous = text;
    text = text.replace(/^#\/p\//i, "").replace(/^\/p\//i, "").replace(/^#/, "").trim();
  }
  return text;
}

function hashPuzzleToken() {
  const match = location.hash.match(/^#\/p\/([^/?#]+)$/);
  return match ? decodeURIComponent(match[1]).trim() : null;
}

function puzzleIdFromHash() {
  const token = hashPuzzleToken();
  if (token && /^[0-9a-fA-F]{4,64}$/.test(token)) return token.toLowerCase();
  return null;
}

function hashProblem() {
  const token = hashPuzzleToken();
  if (!token || puzzleIdFromHash()) return null;
  if (!/^[0-9a-fA-F]+$/.test(token)) {
    return "That is not a puzzle id. Use the short id on a puzzle card, or the full id.";
  }
  return "Enter at least 4 characters of the puzzle id, or the full id.";
}

function openPuzzle(id) {
  const normalized = normalizePuzzleId(id);
  if (!/^[0-9a-fA-F]{4,64}$/.test(normalized)) {
    $("open-id").value = normalized;
    showLookupProblem("That is not a puzzle id. Use the short id on a puzzle card, or the full id.");
    return;
  }
  const clean = normalized.toLowerCase();
  $("open-id").value = clean;
  const next = `#/p/${clean}`;
  if (location.hash !== next) location.hash = next;
  else loadDetail(clean);
}

function showLookupProblem(message, matches) {
  state.selectedId = hashPuzzleToken() || "lookup";
  state.detail = null;
  syncLayout();
  placeholder.hidden = true;
  detailBody.hidden = false;
  detailBody.replaceChildren(el("p", { class: "empty" }, [message]));
  if (matches && matches.length) {
    const items = el("ul", { class: "step-list" });
    for (const match of matches) {
      const button = el("button", { type: "button" }, [
        `${match.puzzle_id.slice(0, 12)} · ${match.clue_count} clues · ${formatTime(match.created_at)}`,
      ]);
      button.addEventListener("click", () => openPuzzle(match.puzzle_id));
      items.append(el("li", null, [button]));
    }
    detailBody.append(items);
  }
}

function showList() {
  if (location.hash && location.hash !== "#/" && location.hash !== "#") location.hash = "#/";
  else clearDetail();
}

function syncLayout() {
  document.body.classList.toggle("showing-detail", Boolean(state.selectedId));
  backButton.hidden = !state.selectedId;
}

function clearDetail() {
  state.selectedId = null;
  state.detail = null;
  syncLayout();
  placeholder.hidden = false;
  detailBody.hidden = true;
  detailBody.replaceChildren();
  renderList();
}

async function loadDetail(id) {
  state.selectedId = id;
  syncLayout();
  placeholder.hidden = true;
  detailBody.hidden = false;
  try {
    const detail = await api(`/api/puzzles/${encodeURIComponent(id)}`);
    if (state.selectedId !== id) return;
    if (detail.puzzle_id && detail.puzzle_id !== id) {
      history.replaceState(null, "", `#/p/${detail.puzzle_id}`);
      state.selectedId = detail.puzzle_id;
    }
    const same =
      state.detail &&
      state.detail.puzzle_id === detail.puzzle_id &&
      (state.detail.steps || []).length === (detail.steps || []).length;
    state.stepCursor = same ? state.stepCursor : 0;
    state.detail = detail;
    renderDetail();
    renderList();
  } catch (error) {
    const matches = error.payload && error.payload.matches;
    showLookupProblem(error.message, matches);
  }
}

function renderDetail() {
  const detail = state.detail;
  if (!detail) return;
  const focusId = document.activeElement && document.activeElement.id;
  const given = lineDigits(detail.givens);
  const solution = lineDigits(detail.solution);
  detailBody.replaceChildren();
  detailBody.append(
    el("p", { class: "fine" }, [
      `${detail.puzzle_id.slice(0, 12)} · ${detail.clue_count} clues · ${formatTime(detail.created_at)}`,
    ]),
  );
  if (detail.solvability === "engine_only") {
    detailBody.append(
      el("p", { class: "engine-banner" }, [
        "The 32 game skills did not finish this puzzle. Steps marked Engine fallback were supplied by dancing links. They are not a human technique.",
      ]),
    );
  }
  const boards = el("div", { class: "boards" });
  boards.append(figure("Givens", drawBoard(given, { label: "Givens", given })));
  boards.append(
    figure(
      "Stored solution",
      drawBoard(solution, { label: "Stored solution", given, solution: true }),
    ),
  );
  detailBody.append(boards);

  const steps = detail.steps || [];
  const section = el("section", { class: "steps" });
  section.append(el("h3", null, ["Solving steps"]));
  if (steps.length === 0) {
    section.append(
      el("div", { class: "empty-steps" }, [
        el("p", null, [NO_STEPS]),
        el("p", null, [
          "The grids above are the stored givens and the stored unique solution. This page does not solve the puzzle to invent a trace.",
        ]),
      ]),
    );
  } else {
    section.append(renderReplay(detail, given));
  }
  detailBody.append(section);
  const meta = el("dl", { class: "meta" });
  meta.append(metaRow("Clues", String(detail.clue_count)));
  meta.append(metaRow("Created", formatTime(detail.created_at)));
  meta.append(metaRow("How solved", formatSolvability(detail.solvability), "prose"));
  meta.append(metaRow("Skills", formatSkillList(detail.skills_used), "prose"));
  meta.append(metaRow("Technique", skillName(detail.hardest_technique), "prose"));
  meta.append(metaRow("Catalog", formatCatalog(detail.trace_catalog_rev), "prose"));
  meta.append(metaRow("Steps", String((detail.steps || []).length)));
  meta.append(metaRow("Id", detail.puzzle_id));
  const facts = el("details", null, [el("summary", null, ["Stored details"])]);
  facts.append(meta);
  const key = el("p", { class: "mono" }, [detail.canonical_key || ""]);
  facts.append(el("p", null, ["Canonical key"]));
  facts.append(key);
  detailBody.append(facts);
  if (focusId) {
    const node = document.getElementById(focusId);
    if (node) node.focus();
  }
}

function formatCatalog(value) {
  if (value == null || String(value).trim() === "") return "Not stored";
  const text = String(value).trim();
  const splitAt = text.indexOf(";");
  const revision = splitAt === -1 ? "" : text.slice(0, splitAt);
  const ids = splitAt === -1 ? text : text.slice(splitAt + 1);
  const names = formatSkillList(ids);
  return revision ? `${names} (${revision})` : names;
}

function metaRow(term, value, kind) {
  const fragment = document.createDocumentFragment();
  fragment.append(el("dt", null, [term]), el("dd", { class: kind === "prose" ? "prose" : "mono" }, [value]));
  return fragment;
}

function figure(caption, board) {
  return el("figure", null, [el("figcaption", null, [caption]), board]);
}

function replayModel(detail, cursor) {
  const digits = lineDigits(detail.givens);
  const steps = detail.steps || [];
  for (let index = 0; index <= cursor && index < steps.length; index += 1) {
    for (const place of steps[index].placements || []) {
      const cell = place.r * 9 + place.c;
      if (cell >= 0 && cell < 81 && place.d >= 1 && place.d <= 9) digits[cell] = place.d;
    }
  }
  const step = steps[cursor] || {};
  const highlight = new Array(81).fill("");
  mark(highlight, step.eliminations, "elimination");
  mark(highlight, step.pattern, "pattern");
  mark(highlight, step.placements, "placement");
  const notes =
    Array.isArray(step.candidates_after) && step.candidates_after.length === 81
      ? step.candidates_after
      : null;
  return { digits, highlight, notes, step };
}

function mark(highlight, cells, name) {
  for (const cell of cells || []) {
    const index = cell.r * 9 + cell.c;
    if (index >= 0 && index < 81) highlight[index] = name;
  }
}

function renderReplay(detail, given) {
  const wrap = el("div", null, []);
  const cursor = Math.min(Math.max(state.stepCursor, 0), detail.steps.length - 1);
  state.stepCursor = cursor;
  const model = replayModel(detail, cursor);
  const lastStep = detail.steps.length - 1;
  const tools = el("div", { class: "step-tools" });
  const firstButton = stepButton("step-first", "First", () => moveStep(-detail.steps.length));
  const previousButton = stepButton("step-prev", "Previous", () => moveStep(-1));
  const nextButton = stepButton("step-next", "Next", () => moveStep(1));
  const lastButton = stepButton("step-last", "Last", () => moveStep(detail.steps.length));
  firstButton.disabled = cursor <= 0;
  previousButton.disabled = cursor <= 0;
  nextButton.disabled = cursor >= lastStep;
  lastButton.disabled = cursor >= lastStep;
  tools.append(firstButton);
  tools.append(previousButton);
  tools.append(el("span", { id: "step-pos" }, [`Step ${cursor + 1} of ${detail.steps.length}`]));
  tools.append(nextButton);
  tools.append(lastButton);
  wrap.append(tools);
  const notesToggle = el("label", { class: "check" }, []);
  const notesInput = el("input", { id: "show-notes", type: "checkbox" });
  notesInput.checked = state.showNotes;
  notesInput.addEventListener("change", () => {
    state.showNotes = notesInput.checked;
    renderDetail();
  });
  notesToggle.append(notesInput, document.createTextNode(" Show candidates"));
  wrap.append(notesToggle);
  wrap.append(
    el("ul", { class: "legend" }, [
      el("li", null, [el("i", { class: "swatch pattern" }), "Pattern"]),
      el("li", null, [el("i", { class: "swatch placement" }), "Placement"]),
      el("li", null, [el("i", { class: "swatch elimination" }), "Elimination"]),
    ]),
  );
  wrap.append(
    drawBoard(model.digits, {
      replay: true,
      label: `Board after step ${cursor + 1}`,
      given,
      highlight: model.highlight,
      notes: model.notes,
      showNotes: state.showNotes,
    }),
  );
  wrap.append(renderReason(model.step));
  const items = el("ol", { class: "step-list" });
  let engineHeading = false;
  detail.steps.forEach((step, index) => {
    const engine = step.skill_id === "dlx_csp";
    if (engine && !engineHeading) {
      engineHeading = true;
      items.append(
        el("li", { class: "engine-heading" }, [
          "Engine fallback, not a human technique",
        ]),
      );
    }
    const button = el("button", { type: "button" }, [
      `${index + 1}. ${skillName(step.skill_id)} — ${clip(step.reason && step.reason.short, 80)}`,
    ]);
    if (engine) button.classList.add("engine");
    if (index === cursor) button.classList.add("selected");
    button.addEventListener("click", () => {
      state.stepCursor = index;
      renderDetail();
    });
    items.append(el("li", null, [button]));
  });
  wrap.append(items);
  return wrap;
}

function stepButton(id, label, onClick) {
  const button = el("button", { type: "button", id }, [label]);
  button.addEventListener("click", onClick);
  return button;
}

function moveStep(delta) {
  if (!state.detail || !state.detail.steps || !state.detail.steps.length) return;
  const next = Math.min(Math.max(state.stepCursor + delta, 0), state.detail.steps.length - 1);
  if (next === state.stepCursor) return;
  state.stepCursor = next;
  renderDetail();
}

function renderReason(step) {
  const reason = (step && step.reason) || {};
  const engine = step && step.skill_id === "dlx_csp";
  const box = el("article", { class: engine ? "reason engine" : "reason" });
  if (engine) {
    box.append(el("p", { class: "engine-badge" }, ["Engine fallback"]));
    box.append(
      el("p", { class: "engine-note" }, ["Not a human technique. Dancing links supplied this step."]),
    );
  }
  const skill = skillName(step && step.skill_id);
  if (skill && skill !== "Not stored") box.append(el("p", { class: "step-skill" }, [skill]));
  if (reason.short) box.append(el("h3", null, [reason.short]));
  let any = Boolean(reason.short);
  for (const [label, key] of [
    ["Observation", "observation"],
    ["Deduction", "deduction"],
    ["Action", "action"],
    ["Detail", "detailed"],
  ]) {
    const text = key === "deduction" ? shownDeduction(step) : reason[key];
    if (text) {
      any = true;
      const paragraph = el("p", null, []);
      paragraph.append(el("span", { class: "label" }, [label]));
      paragraph.append(document.createTextNode(text));
      box.append(paragraph);
    }
  }
  if (!any) box.append(el("p", null, ["This step has no reason text."]));
  const facts = {
    facts: step ? step.facts ?? null : null,
    pattern: (step && step.pattern) || [],
    placements: (step && step.placements) || [],
    eliminations: (step && step.eliminations) || [],
  };
  const details = el("details", null, [el("summary", null, ["Stored step data"])]);
  details.append(el("pre", null, [JSON.stringify(facts, null, 2)]));
  box.append(details);
  return box;
}

function clip(text, max) {
  const value = String(text || "");
  return value.length > max ? `${value.slice(0, max - 1)}…` : value;
}

async function startGeneration() {
  setNotice("", false);
  const clues = Number(cluesInput.value);
  if (!Number.isInteger(clues) || clues < 0 || clues > 81) {
    setNotice("Clues must be a whole number from 0 to 81.", true);
    return;
  }
  const seed = seedInput.value.trim();
  if (seed !== "" && !/^\d+$/.test(seed)) {
    setNotice("Seed must be a whole number, or blank for a random one.", true);
    return;
  }
  const rawLimit = String($("run-limit").value).trim();
  if (!/^\d+$/.test(rawLimit)) {
    setNotice(
      "This run must be a whole number from 0 up. Use 0 to keep going until Stop.",
      true,
    );
    return;
  }
  const payload = { clues, minimal: minimalInput.checked, limit: rawLimit };
  if (seed !== "") payload.seed = seed;
  try {
    state.status = await api("/api/generate/start", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(payload),
    });
    renderStatus();
    await refreshList();
  } catch (error) {
    setNotice(error.message, true);
  }
}

async function stopGeneration() {
  setNotice("", false);
  try {
    state.status = await api("/api/generate/stop", { method: "POST" });
    renderStatus();
    await refreshList();
  } catch (error) {
    setNotice(error.message, true);
  }
}

function resetFilters() {
  $("clue-min").value = "0";
  $("clue-max").value = "81";
  $("created-after").value = "";
  $("created-before").value = "";
  $("skills-mode").value = "any";
  $("skills-value").value = "";
  setSolvability("any");
  $("technique-mode").value = "any";
  $("technique-value").value = "";
  syncFilterInputs();
  state.offset = 0;
  refreshList().catch((error) => setNotice(error.message, true));
}

function renderRescan(status) {
  const pill = $("rescan-pill");
  const running = status && status.status === "running";
  const paused = status && status.status === "paused";
  pill.textContent = running ? "Running" : paused ? "Paused" : "Stopped";
  pill.className = running ? "pill running" : paused ? "pill stopping" : "pill stopped";
  $("rescan-updated").textContent = status ? String(status.updated) : "0";
  $("rescan-unfinished").textContent = status ? String(status.unfinished) : "0";
  $("rescan-skipped").textContent = status ? String(status.skipped) : "0";
  $("rescan-errors").textContent = status ? String(status.errors) : "0";
  $("rescan-start").disabled = running;
  $("rescan-pause").disabled = !running;
  $("rescan-resume").disabled = !paused;
  const error = $("rescan-error");
  const message = status && status.last_error;
  if (message) {
    error.hidden = false;
    $("rescan-error-label").textContent = running ? "This run" : "Previous run";
    $("rescan-error-text").textContent = message;
    const open = $("rescan-error-open");
    const puzzleId = status.last_error_puzzle_id;
    open.hidden = !puzzleId;
    open.onclick = () => {
      if (puzzleId) openPuzzle(puzzleId);
    };
  } else {
    error.hidden = true;
    $("rescan-error-text").textContent = "";
  }
}

async function refreshRescan() {
  const status = await api("/api/rescan/status");
  renderRescan(status);
  return status;
}

async function postRescan(path, body) {
  const status = await api(path, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: body ? JSON.stringify(body) : "",
  });
  renderRescan(status);
}

async function poll() {
  if (pollBusy) return;
  pollBusy = true;
  try {
    const previousBank = state.status ? state.status.bank_count : null;
    const previousStored = state.status ? state.status.stored : null;
    await refreshStatus();
    clearFetchProblem();
    const before = state.rescanUpdated;
    const openId = state.selectedId;
    const rescan = await refreshRescan();
    state.rescanUpdated = rescan ? rescan.updated : 0;
    const rescanMoved = state.rescanUpdated !== before;
    const bankChanged = state.status.bank_count !== previousBank;
    if (bankChanged || state.status.stored !== previousStored || rescanMoved) {
      await refreshList();
    }
    if (state.page === "statistics" && (bankChanged || rescanMoved)) {
      await loadStatistics();
    }
    if (rescanMoved && openId && /^[0-9a-f]{4,64}$/.test(openId) && state.selectedId === openId) {
      await loadDetail(openId);
    }
  } catch (error) {
    noteFetchProblem();
  } finally {
    pollBusy = false;
  }
}

function bindEvents() {
  $("tab-puzzles").addEventListener("click", () => showPage("puzzles"));
  $("tab-stats").addEventListener("click", () => showPage("statistics"));
  $("stats-refresh").addEventListener("click", () => loadStatistics());
  $("stats-list-close").addEventListener("click", () => closeClassList());
  startButton.addEventListener("click", () => startGeneration());
  stopButton.addEventListener("click", () => stopGeneration());
  $("rescan-start").addEventListener("click", () => {
    postRescan("/api/rescan/start", { all: $("rescan-all").checked }).catch((error) => {
      $("rescan-error").hidden = false;
      $("rescan-error-label").textContent = "Could not start";
      $("rescan-error-text").textContent = error.message;
    });
  });
  $("rescan-pause").addEventListener("click", () => {
    postRescan("/api/rescan/pause").catch((error) => {
      $("rescan-error").hidden = false;
      $("rescan-error-label").textContent = "Could not pause";
      $("rescan-error-text").textContent = error.message;
    });
  });
  $("rescan-resume").addEventListener("click", () => {
    postRescan("/api/rescan/resume").catch((error) => {
      $("rescan-error").hidden = false;
      $("rescan-error-text").textContent = error.message;
    });
  });
  $("rescan-error-dismiss").addEventListener("click", () => {
    postRescan("/api/rescan/dismiss").catch((error) => {
      $("rescan-error").hidden = false;
      $("rescan-error-text").textContent = error.message;
    });
  });
  minimalInput.addEventListener("change", () => renderStatus());
  $("filters").addEventListener("submit", (event) => {
    event.preventDefault();
    const min = Number($("clue-min").value);
    const max = Number($("clue-max").value);
    if (min > max) {
      setNotice("Clue minimum cannot be above the maximum.", true);
      return;
    }
    if (!datesLookValid()) return;
    setNotice("", false);
    state.offset = 0;
    refreshList().catch((error) => setNotice(error.message, true));
  });
  $("reset-filters").addEventListener("click", () => resetFilters());
  $("refresh").addEventListener("click", () => {
    refreshList().catch((error) => setNotice(error.message, true));
  });
  $("skills-mode").addEventListener("change", syncFilterInputs);
  $("technique-mode").addEventListener("change", syncFilterInputs);
  backButton.addEventListener("click", () => showList());
  $("open-form").addEventListener("submit", (event) => {
    event.preventDefault();
    const id = $("open-id").value.trim();
    if (!id) return;
    openPuzzle(id);
  });
  window.addEventListener("hashchange", () => followHash());
  document.addEventListener("keydown", (event) => {
    if (!state.detail || !state.detail.steps || !state.detail.steps.length) return;
    const tag = document.activeElement && document.activeElement.tagName;
    if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
    if (event.key === "ArrowRight") {
      event.preventDefault();
      moveStep(1);
    }
    if (event.key === "ArrowLeft") {
      event.preventDefault();
      moveStep(-1);
    }
  });
}

function datesLookValid() {
  for (const id of ["created-after", "created-before"]) {
    const value = $(id).value.trim();
    if (value && !/^\d{4}-\d{2}-\d{2}$/.test(value)) {
      setNotice("Dates must look like YYYY-MM-DD.", true);
      return false;
    }
  }
  return true;
}

function followHash() {
  if (location.hash.startsWith("#/p/")) {
    const cleaned = normalizePuzzleId(location.hash);
    if (/^[0-9a-fA-F]{4,64}$/.test(cleaned)) {
      const next = `#/p/${cleaned.toLowerCase()}`;
      if (location.hash !== next) {
        location.hash = next;
        return;
      }
    }
  }
  const problem = hashProblem();
  if (problem) {
    showLookupProblem(problem);
    return;
  }
  const id = puzzleIdFromHash();
  if (id) {
    if (state.page !== "puzzles") showPage("puzzles");
    loadDetail(id);
  }
  else if (location.hash.startsWith("#/p/")) {
    showLookupProblem("That is not a puzzle id. Use the short id on a puzzle card, or the full id.");
  } else clearDetail();
}

async function boot() {
  bindEvents();
  syncFilterInputs();
  followHash();
  await poll();
  setInterval(poll, 1000);
}

boot().catch(() => noteFetchProblem());
