import type { DerivedDef, DerivedSource, SignalSeries } from "./types";

export type { DerivedDef, DerivedSource };

type Node =
  | { kind: "number"; value: number }
  | { kind: "ref"; name: string }
  | { kind: "unary"; op: "-"; value: Node }
  | {
      kind: "binary";
      op: "+" | "-" | "*" | "/" | ">" | "<" | ">=" | "<=" | "==" | "!=";
      left: Node;
      right: Node;
    }
  | { kind: "call"; name: string; args: Node[] };

interface Token {
  kind: "number" | "ref" | "name" | "op" | "paren" | "comma" | "end";
  text: string;
  value?: number;
}

function tokenize(source: string): Token[] {
  const tokens: Token[] = [];
  let i = 0;
  while (i < source.length) {
    const ch = source[i];
    if (/\s/.test(ch)) {
      i += 1;
      continue;
    }
    const pair = source.slice(i, i + 2);
    if ([">=", "<=", "==", "!="].includes(pair)) {
      tokens.push({ kind: "op", text: pair });
      i += 2;
      continue;
    }
    if ("+-*/<>".includes(ch)) {
      tokens.push({ kind: "op", text: ch });
      i += 1;
      continue;
    }
    if (ch === "(" || ch === ")") {
      tokens.push({ kind: "paren", text: ch });
      i += 1;
      continue;
    }
    if (ch === ",") {
      tokens.push({ kind: "comma", text: ch });
      i += 1;
      continue;
    }
    if (ch === "[") {
      const end = source.indexOf("]", i + 1);
      if (end < 0) throw new Error("missing ]");
      const name = source.slice(i + 1, end).trim();
      if (!name) throw new Error("empty [signal]");
      tokens.push({ kind: "ref", text: name });
      i = end + 1;
      continue;
    }
    const number = /^\d+(?:\.\d*)?|^\.\d+/.exec(source.slice(i));
    if (number) {
      tokens.push({ kind: "number", text: number[0], value: Number(number[0]) });
      i += number[0].length;
      continue;
    }
    const name = /^[A-Za-z_]\w*/.exec(source.slice(i));
    if (name) {
      tokens.push({ kind: "name", text: name[0] });
      i += name[0].length;
      continue;
    }
    throw new Error(`unexpected '${ch}'`);
  }
  tokens.push({ kind: "end", text: "" });
  return tokens;
}

class Parser {
  private index = 0;

  constructor(private tokens: Token[]) {}

  private peek(): Token {
    return this.tokens[this.index];
  }

  private take(kind: Token["kind"], text?: string): Token {
    const token = this.peek();
    if (token.kind !== kind || (text !== undefined && token.text !== text)) {
      throw new Error(`expected ${text ?? kind}`);
    }
    this.index += 1;
    return token;
  }

  parse(): Node {
    const node = this.expression();
    if (this.peek().kind !== "end") throw new Error("unexpected trailing input");
    return node;
  }

  private expression(): Node {
    let node = this.additive();
    while (
      this.peek().kind === "op" &&
      [">", "<", ">=", "<=", "==", "!="].includes(this.peek().text)
    ) {
      const op = this.take("op").text as
        | ">"
        | "<"
        | ">="
        | "<="
        | "=="
        | "!=";
      node = { kind: "binary", op, left: node, right: this.additive() };
    }
    return node;
  }

  private additive(): Node {
    let node = this.term();
    while (
      this.peek().kind === "op" &&
      (this.peek().text === "+" || this.peek().text === "-")
    ) {
      const op = this.take("op").text as "+" | "-";
      node = { kind: "binary", op, left: node, right: this.term() };
    }
    return node;
  }

  private term(): Node {
    let node = this.factor();
    while (
      this.peek().kind === "op" &&
      (this.peek().text === "*" || this.peek().text === "/")
    ) {
      const op = this.take("op").text as "*" | "/";
      node = { kind: "binary", op, left: node, right: this.factor() };
    }
    return node;
  }

  private factor(): Node {
    const token = this.peek();
    if (token.kind === "op" && token.text === "-") {
      this.take("op");
      return { kind: "unary", op: "-", value: this.factor() };
    }
    if (token.kind === "number") {
      this.take("number");
      return { kind: "number", value: token.value ?? 0 };
    }
    if (token.kind === "ref") {
      this.take("ref");
      return { kind: "ref", name: token.text };
    }
    if (token.kind === "paren" && token.text === "(") {
      this.take("paren", "(");
      const node = this.expression();
      this.take("paren", ")");
      return node;
    }
    if (token.kind === "name") {
      const name = this.take("name").text;
      this.take("paren", "(");
      const args: Node[] = [];
      if (!(this.peek().kind === "paren" && this.peek().text === ")")) {
        args.push(this.expression());
        while (this.peek().kind === "comma") {
          this.take("comma");
          args.push(this.expression());
        }
      }
      this.take("paren", ")");
      return { kind: "call", name, args };
    }
    throw new Error("expected a value");
  }
}

function collectRefs(node: Node, out: Set<string>) {
  if (node.kind === "ref") out.add(node.name);
  else if (node.kind === "unary") collectRefs(node.value, out);
  else if (node.kind === "binary") {
    collectRefs(node.left, out);
    collectRefs(node.right, out);
  } else if (node.kind === "call") {
    for (const arg of node.args) collectRefs(arg, out);
  }
}

/// The minimum an expression needs to resolve a `[reference]`: a stable key,
/// a display name and the bus label used in `[Bus:name]`. Chart lanes and
/// catalog entries both satisfy this.
export interface DerivedReference {
  key: string;
  name: string;
  bus: string;
  /// Optional frame/name qualifier for `[Bus:Frame:Signal]` when one bus
  /// carries the same signal name in two frames.
  frame?: string;
  /// The hex id (CAN) or slot token accepted as the same frame qualifier.
  frameId?: string;
}

function resolveRefs<T extends DerivedReference>(
  names: Set<string>,
  series: T[],
): { refs: Map<string, T>; error?: string } {
  const refs = new Map<string, T>();
  for (const name of names) {
    const exact = series.filter(
      (signal) =>
        signal.name === name ||
        `${signal.bus}:${signal.name}` === name ||
        (signal.frame !== undefined &&
          `${signal.bus}:${signal.frame}:${signal.name}` === name) ||
        (signal.frameId !== undefined &&
          `${signal.bus}:${signal.frameId}:${signal.name}` === name) ||
        signal.key === name,
    );
    if (exact.length === 0) {
      return { refs, error: `unknown signal [${name}]` };
    }
    if (exact.length > 1) {
      return {
        refs,
        error: `[${name}] is ambiguous; use [Bus:Message:Signal]`,
      };
    }
    refs.set(name, exact[0]);
  }
  return { refs };
}

function valueAt(points: [number, number][], t: number): number | null {
  if (points.length === 0) return null;
  if (t <= points[0][0]) return points[0][1];
  const last = points[points.length - 1];
  if (t >= last[0]) return last[1];
  let lo = 0;
  let hi = points.length - 1;
  while (lo + 1 < hi) {
    const mid = (lo + hi) >> 1;
    if (points[mid][0] <= t) lo = mid;
    else hi = mid;
  }
  const [t0, v0] = points[lo];
  const [t1, v1] = points[hi];
  return t1 > t0 ? v0 + ((v1 - v0) * (t - t0)) / (t1 - t0) : v0;
}

function roundHalfAway(value: number): number {
  return value >= 0 ? Math.floor(value + 0.5) : Math.ceil(value - 0.5);
}

function sign(value: number): number {
  return value > 0 ? 1 : value < 0 ? -1 : 0;
}

interface DerivedState {
  lastT: number | null;
  lastValue: number;
  accum: number;
  lowpass: number;
}

function emptyState(): DerivedState {
  return { lastT: null, lastValue: 0, accum: 0, lowpass: 0 };
}

function refValue(
  refs: Map<string, SignalSeries>,
  name: string,
  t: number,
): number | null {
  const signal = refs.get(name);
  return signal ? valueAt(signal.points, t) : null;
}

function integralStep(state: DerivedState, t: number, value: number): number {
  if (state.lastT === null || t < state.lastT) {
    state.lastT = t;
    state.lastValue = value;
    state.accum = 0;
    return 0;
  }
  if (t === state.lastT) return state.accum;
  const dt = t - state.lastT;
  state.accum += ((state.lastValue + value) / 2) * dt;
  state.lastT = t;
  state.lastValue = value;
  return state.accum;
}

function lowpassStep(
  state: DerivedState,
  t: number,
  value: number,
  tau: number,
): number {
  if (state.lastT === null || t < state.lastT) {
    state.lastT = t;
    state.lowpass = value;
    return value;
  }
  if (t === state.lastT) return state.lowpass;
  const dt = t - state.lastT;
  const alpha = dt / (tau + dt);
  state.lowpass += alpha * (value - state.lowpass);
  state.lastT = t;
  return state.lowpass;
}

function windowPoints(
  refs: Map<string, SignalSeries>,
  name: string,
  from: number,
  to: number,
): [number, number][] {
  const series = refs.get(name);
  if (!series) return [];
  const points = series.points;
  let lo = 0;
  let hi = points.length;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (points[mid][0] < from - 1e-9) lo = mid + 1;
    else hi = mid;
  }
  const start = lo;
  hi = points.length;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (points[mid][0] <= to + 1e-9) lo = mid + 1;
    else hi = mid;
  }
  return points.slice(start, lo);
}

function windowValue(
  name: string,
  points: [number, number][],
): number | null {
  if (points.length === 0) return null;
  const values = points.map(([, value]) => value);
  switch (name) {
    case "moving_avg":
      return values.reduce((sum, value) => sum + value, 0) / values.length;
    case "moving_min":
      return Math.min(...values);
    case "moving_max":
      return Math.max(...values);
    case "moving_rms":
      return Math.sqrt(
        values.reduce((sum, value) => sum + value * value, 0) / values.length,
      );
    case "integral": {
      if (points.length < 2) return 0;
      let area = 0;
      for (let i = 1; i < points.length; i += 1) {
        const dt = points[i][0] - points[i - 1][0];
        area += ((points[i - 1][1] + points[i][1]) / 2) * dt;
      }
      return area;
    }
    case "slope": {
      if (points.length < 2) return null;
      const x0 = points[0][0];
      const n = points.length;
      const meanX =
        points.reduce((sum, [t]) => sum + (t - x0), 0) / n;
      const meanY = values.reduce((sum, value) => sum + value, 0) / n;
      let covariance = 0;
      let variance = 0;
      for (const [t, value] of points) {
        const x = t - x0 - meanX;
        const y = value - meanY;
        covariance += x * y;
        variance += x * x;
      }
      return variance === 0 ? 0 : covariance / variance;
    }
    default:
      return null;
  }
}

function evaluate(
  node: Node,
  t: number,
  refs: Map<string, SignalSeries>,
  state: DerivedState,
): number | null {
  switch (node.kind) {
    case "number":
      return node.value;
    case "ref": {
      const signal = refs.get(node.name);
      return signal ? valueAt(signal.points, t) : null;
    }
    case "unary": {
      const value = evaluate(node.value, t, refs, state);
      return value === null ? null : -value;
    }
    case "binary": {
      const left = evaluate(node.left, t, refs, state);
      const right = evaluate(node.right, t, refs, state);
      if (left === null || right === null) return null;
      switch (node.op) {
        case "+":
          return left + right;
        case "-":
          return left - right;
        case "*":
          return left * right;
        case "/":
          return right === 0 ? null : left / right;
        case ">":
          return left > right ? 1 : 0;
        case "<":
          return left < right ? 1 : 0;
        case ">=":
          return left >= right ? 1 : 0;
        case "<=":
          return left <= right ? 1 : 0;
        case "==":
          return left === right ? 1 : 0;
        case "!=":
          return left !== right ? 1 : 0;
      }
      return null;
    }
    case "call": {
      if (node.name === "integral" && node.args.length === 1) {
        const ref = node.args[0];
        if (ref.kind !== "ref") return null;
        const value = refValue(refs, ref.name, t);
        return value === null ? null : integralStep(state, t, value);
      }
      if (node.name === "lowpass" && node.args.length === 2) {
        const ref = node.args[0];
        const tau = node.args[1];
        if (ref.kind !== "ref" || tau.kind !== "number" || !(tau.value > 0)) {
          return null;
        }
        const value = refValue(refs, ref.name, t);
        return value === null ? null : lowpassStep(state, t, value, tau.value);
      }
      if (
        [
          "moving_avg",
          "moving_min",
          "moving_max",
          "moving_rms",
          "integral",
          "slope",
        ].includes(node.name)
      ) {
        const signal = node.args[0];
        const window = node.args[1];
        if (
          signal?.kind !== "ref" ||
          window?.kind !== "number" ||
          !(window.value > 0)
        ) {
          return null;
        }
        const points = windowPoints(
          refs,
          signal.name,
          t - window.value,
          t,
        );
        return windowValue(node.name, points);
      }
      const values = node.args.map((arg) => evaluate(arg, t, refs, state));
      if (values.some((value) => value === null)) return null;
      const nums = values as number[];
      switch (node.name) {
        case "abs":
          return Math.abs(nums[0]);
        case "sqrt":
          return nums[0] >= 0 ? Math.sqrt(nums[0]) : null;
        case "round":
          return roundHalfAway(nums[0]);
        case "floor":
          return Math.floor(nums[0]);
        case "ceil":
          return Math.ceil(nums[0]);
        case "sign":
          return sign(nums[0]);
        case "clamp":
          return Math.min(Math.max(nums[0], nums[1]), nums[2]);
        case "pow": {
          const value = Math.pow(nums[0], nums[1]);
          return Number.isFinite(value) ? value : null;
        }
        case "log":
          return nums[0] > 0 ? Math.log(nums[0]) : null;
        case "log10":
          return nums[0] > 0 ? Math.log10(nums[0]) : null;
        case "exp": {
          const value = Math.exp(nums[0]);
          return Number.isFinite(value) ? value : null;
        }
        case "mod":
          return nums[1] === 0 ? null : nums[0] % nums[1];
        case "atan2":
          return Math.atan2(nums[0], nums[1]);
        case "min":
          return Math.min(...nums);
        case "max":
          return Math.max(...nums);
        default:
          return null;
      }
    }
  }
}

function invalidCall(node: Node): string | null {
  if (node.kind === "unary") return invalidCall(node.value);
  if (node.kind === "binary") {
    return invalidCall(node.left) ?? invalidCall(node.right);
  }
  if (node.kind === "call") {
    if (node.name === "integral") {
      if (node.args.length !== 1 && node.args.length !== 2) {
        return "integral() takes [signal] or [signal] and a window in seconds";
      }
      if (node.args[0].kind !== "ref") {
        return "integral() needs a direct [signal] reference";
      }
      if (node.args.length === 2) {
        const window = node.args[1];
        if (window.kind !== "number" || !(window.value > 0)) {
          return "integral() window must be a positive number of seconds";
        }
      }
    } else if (node.name === "lowpass") {
      if (node.args.length !== 2) {
        return "lowpass() takes a [signal] and a time constant in seconds";
      }
      if (node.args[0].kind !== "ref") {
        return "lowpass() needs a direct [signal] reference";
      }
      const tau = node.args[1];
      if (tau.kind !== "number" || !(tau.value > 0)) {
        return "lowpass() time constant must be a positive number of seconds";
      }
    } else {
      const windowNames = [
        "moving_avg",
        "moving_min",
        "moving_max",
        "moving_rms",
        "slope",
      ];
      const one = [
        "abs",
        "sqrt",
        "round",
        "floor",
        "ceil",
        "sign",
        "log",
        "log10",
        "exp",
      ];
      const two = ["pow", "mod", "atan2"];
      if (windowNames.includes(node.name)) {
        if (node.args.length !== 2) {
          return `${node.name}() takes a [signal] and a window in seconds`;
        }
        if (node.args[0].kind !== "ref") {
          return `${node.name}() needs a direct [signal] reference`;
        }
        const window = node.args[1];
        if (window.kind !== "number" || !(window.value > 0)) {
          return `${node.name}() window must be a positive number of seconds`;
        }
      } else if (one.includes(node.name)) {
        if (node.args.length !== 1) {
          return `${node.name}() takes one argument`;
        }
      } else if (two.includes(node.name)) {
        if (node.args.length !== 2) {
          return `${node.name}() takes two arguments`;
        }
      } else if (node.name === "clamp") {
        if (node.args.length !== 3) {
          return "clamp() takes three arguments";
        }
      } else if (node.name === "min" || node.name === "max") {
        if (node.args.length === 0) {
          return `${node.name}() takes arguments`;
        }
      } else {
        return `unknown function ${node.name}()`;
      }
    }
    for (const arg of node.args) {
      const error = invalidCall(arg);
      if (error) return error;
    }
  }
  return null;
}

function statefulCount(node: Node): number {
  if (node.kind === "unary") return statefulCount(node.value);
  if (node.kind === "binary") {
    return statefulCount(node.left) + statefulCount(node.right);
  }
  if (node.kind === "call") {
    const own =
      node.name === "lowpass" ||
      (node.name === "integral" && node.args.length === 1)
        ? 1
        : 0;
    return own + node.args.reduce((sum, arg) => sum + statefulCount(arg), 0);
  }
  return 0;
}

export function validateDerivedExpression(
  expression: string,
  series: DerivedReference[],
): string | null {
  try {
    const ast = new Parser(tokenize(expression)).parse();
    const callError = invalidCall(ast);
    if (callError) return callError;
    if (statefulCount(ast) > 1) {
      return "use at most one integral()/lowpass() per derived signal; chain derived signals instead";
    }
    const names = new Set<string>();
    collectRefs(ast, names);
    if (names.size === 0) return "reference at least one [signal]";
    const resolved = resolveRefs(names, series);
    if (resolved.error) return resolved.error;
    return null;
  } catch (e) {
    return e instanceof Error ? e.message : String(e);
  }
}

/// The exact lanes the editor resolved for each `[reference]`. The core uses
/// these instead of guessing by name, so an observer that later watches a
/// same-named signal on another bus cannot turn a working lane ambiguous.
export function resolveDerivedSources(
  expression: string,
  series: DerivedReference[],
): DerivedSource[] {
  try {
    const ast = new Parser(tokenize(expression)).parse();
    const names = new Set<string>();
    collectRefs(ast, names);
    const resolved = resolveRefs(names, series);
    // Keep whatever resolved even when one reference did not: the core falls
    // back to name resolution only for the missing ones.
    return [...resolved.refs.entries()].map(([name, signal]) => ({
      name,
      key: signal.key,
    }));
  } catch {
    return [];
  }
}

/// Rising-edge times where the condition becomes true. Used by the event
/// jump dialog; the condition uses the same grammar as derived channels.
export function conditionEvents(
  expression: string,
  series: SignalSeries[],
): { times: number[]; error: string | null } {
  const error = validateDerivedExpression(expression, series);
  if (error) return { times: [], error };
  try {
    const ast = new Parser(tokenize(expression)).parse();
    const names = new Set<string>();
    collectRefs(ast, names);
    const resolved = resolveRefs(names, series);
    if (resolved.error) return { times: [], error: resolved.error };
    const base = [...resolved.refs.values()][0];
    const times: number[] = [];
    const state = emptyState();
    let previous = false;
    for (const [t] of base.points) {
      const value = evaluate(ast, t, resolved.refs, state);
      const truth = value !== null && value > 0;
      if (truth && !previous) times.push(t);
      previous = truth;
    }
    return { times, error: null };
  } catch (e) {
    return { times: [], error: e instanceof Error ? e.message : String(e) };
  }
}

function csvNumber(value: number): string {
  let text = value.toFixed(6);
  if (text.includes(".")) {
    while (text.endsWith("0")) text = text.slice(0, -1);
    if (text.endsWith(".")) text = text.slice(0, -1);
  }
  return text;
}

/// Wide, time-aligned CSV of everything on the chart. Derived channels are
/// core series by now, so they arrive here like any other lane.
/// Sample-and-hold at a 10 ms floor.
export function buildAlignedCsv(
  series: SignalSeries[],
  fromS: number,
  toS: number,
): string {
  if (!(fromS < toS) || series.length === 0) return "time_s\n";
  const step = Math.max(0.01, (toS - fromS) / 20_000);
  const rows = series.map((signal) => ({
    points: signal.points,
    index: 0,
    last: null as number | null,
  }));
  let out = "time_s";
  for (const signal of series) out += `,${signal.bus}:${signal.name}`;
  out += "\n";
  for (let t = fromS; t <= toS + 1e-9; t += step) {
    out += csvNumber(t);
    for (const row of rows) {
      while (row.index < row.points.length && row.points[row.index][0] <= t) {
        row.last = row.points[row.index][1];
        row.index += 1;
      }
      out += ",";
      if (row.last !== null) out += csvNumber(row.last);
    }
    out += "\n";
  }
  return out;
}
