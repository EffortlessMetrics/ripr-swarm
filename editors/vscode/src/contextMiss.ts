/**
 * What palette `Copy Context` says when `ripr context` has no finding for the
 * cursor line. The CLI refuses that selector with exit code 2, which used to
 * surface as "ripr context failed", as if something broke.
 *
 * The `--json` refusal document (`cli_refusal`, code `selector_miss`) carries
 * the same prose and no structured line list, so this reads the producer's
 * sentences (`no_finding_matched` and `location_miss_cause` in
 * `crates/ripr/src/app/explain.rs`, `location_miss_hint` in `selector.rs`).
 * `test-fixtures/context-miss/messages.json` pins the wording on both sides:
 * a Rust test asserts the producer still writes each clause, and a mocha test
 * asserts this reader still understands it. Unknown wording falls back to the
 * plain failure warning.
 */

export interface ContextMiss {
  /** Lines of the asked file that the refusal says hold findings. */
  findingLines: number[];
  /** The refusal listed only the lines nearest the cursor. */
  nearestOnly: boolean;
  /** The refusal says the run may have missed or skipped something. */
  limited: boolean;
  /** The refusal says uncommitted edits were left out of the run. */
  uncommittedNotAnalyzed: boolean;
}

/**
 * The miss behind `message`, or `undefined` when the failure is not a
 * "no finding matched" refusal of exactly `selector`.
 */
export function parseContextMiss(message: string, selector: string): ContextMiss | undefined {
  // The CLI quotes the selector as a Rust debug string, which matches JSON
  // quoting for the paths a selector can hold.
  if (!message.includes(`no finding matched ${JSON.stringify(selector)}`)) {
    return undefined;
  }
  const file = selector.slice(0, selector.lastIndexOf(':')).replace(/\\/g, '/');
  const lines = new Set<number>();
  let nearestOnly = false;

  // "No finding is at line 1, but this run has ... of that file: it is at
  // src/a.rs:4. Retry with ...; src/a.rs:9 holds several findings, ..."
  const sameFile = /but this run has [^:]+ of that file: ([^\n]*)/.exec(message);
  if (sameFile) {
    const clause = sameFile[1];
    nearestOnly = /\bthe \d+ nearest of \d+ are /.test(clause);
    const escaped = file.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
    for (const match of clause.matchAll(new RegExp(`(?:^| )${escaped}:(\\d+)`, 'g'))) {
      lines.add(Number(match[1]));
    }
  }
  // "Findings in src/a.rs are on lines 4, 9 (and 2 more); ..."
  const hint = /Findings in (\S.*?) are on lines? (\d+(?:, \d+)*)( \(and \d+ more\))?/.exec(message);
  if (hint && hint[1] === file) {
    nearestOnly = nearestOnly || hint[3] !== undefined;
    for (const line of hint[2].split(', ')) {
      lines.add(Number(line));
    }
  }
  return {
    findingLines: [...lines].sort((left, right) => left - right),
    nearestOnly,
    limited: /analysis was incomplete|Analysis of this scope was incomplete|Analysis limitations for this run|left out by the configured/i
      .test(message),
    uncommittedNotAnalyzed: message.includes('Uncommitted tracked edits exist'),
  };
}

/** The listed line closest to `line`, the one a "Go to Line" button names. */
export function nearestFindingLine(miss: ContextMiss, line: number): number | undefined {
  return [...miss.findingLines]
    .sort((left, right) => Math.abs(left - line) - Math.abs(right - line) || left - right)[0];
}

export function contextMissMessage(miss: ContextMiss, file: string, line: number): string {
  const parts = [`No ripr finding on line ${line} of ${file}.`];
  const lines = miss.findingLines;
  if (lines.length === 1) {
    parts.push(miss.nearestOnly
      ? `The nearest finding in this file is on line ${lines[0]}.`
      : `This file has a finding on line ${lines[0]}.`);
  } else if (lines.length > 1) {
    parts.push(`${miss.nearestOnly ? 'The nearest findings in this file are' : 'This file has findings'} on lines ${lines.join(', ')}.`);
  }
  if (miss.limited) {
    parts.push('ripr did not analyze everything here, so a finding may be missing; see ripr output.');
  }
  if (miss.uncommittedNotAnalyzed) {
    parts.push('Uncommitted edits were not analyzed.');
  }
  return parts.join(' ');
}
