/// Parsed form of a measurement filter (`CAN1:100`, `FR0:13`, bare `100`).
/// Empty text means "everything". This is the same token language the
/// recorder uses, kept client-side so window modules can pre-filter rows
/// without a round-trip.
type FilterToken =
  | { kind: "can"; channel: number | null; id: number; ext: boolean }
  | { kind: "fr"; bus: number; slot: number };

export interface MeasurementFilterTarget {
  kind: string;
  ch: number;
  id: number;
  ext: boolean;
}

export function parseMeasurementFilter(text: string): FilterToken[] {
  const tokens: FilterToken[] = [];
  for (const raw of text.split(/[,;\s]+/)) {
    const token = raw.trim();
    if (!token) continue;
    const fr = /^fr(\d+):(\d+)$/i.exec(token);
    if (fr) {
      tokens.push({
        kind: "fr",
        bus: Number(fr[1]),
        slot: Number(fr[2]),
      });
      continue;
    }
    const can = /^can(\d+):([0-9a-f]+)(x?)$/i.exec(token);
    if (can) {
      const id = Number.parseInt(can[2], 16);
      if (Number.isFinite(id) && id > 0) {
        tokens.push({
          kind: "can",
          channel: Math.max(0, Number(can[1]) - 1),
          id,
          ext: can[3].toLowerCase() === "x",
        });
      }
      continue;
    }
    const bare = /^([0-9a-f]+)(x?)$/i.exec(token);
    if (bare) {
      const id = Number.parseInt(bare[1], 16);
      if (Number.isFinite(id) && id > 0) {
        tokens.push({
          kind: "can",
          channel: null,
          id,
          ext: bare[2].toLowerCase() === "x",
        });
      }
    }
  }
  return tokens;
}

export function measurementFilterPredicate(
  text: string,
): (target: MeasurementFilterTarget) => boolean {
  const tokens = parseMeasurementFilter(text);
  if (tokens.length === 0) return () => true;
  return (target) =>
    tokens.some((token) => {
      if (token.kind === "fr") {
        return (
          target.kind === "fr" &&
          target.ch === token.bus &&
          target.id === token.slot
        );
      }
      return (
        target.kind === "can" &&
        target.id === token.id &&
        target.ext === token.ext &&
        (token.channel === null || token.channel === target.ch)
      );
    });
}

export function measurementFilterMatches(
  text: string,
  target: MeasurementFilterTarget,
): boolean {
  return measurementFilterPredicate(text)(target);
}
