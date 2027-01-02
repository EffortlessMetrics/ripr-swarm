#!/usr/bin/env python3
"""Source-review disposition admission for merge-ready qualification (#8157).

Human prose, quoted examples, and historical observations are not disposition
fields. A current positive attestation is either:

- a column-zero readiness marker on the first substantive review line; or
- an explicit ``disposition: SOURCE_REVIEW_READY`` / ``disposition: REVIEW_READY``
  field on its own line outside fenced examples; or
- a column-zero ``VERDICT: APPROVE <full head SHA>`` first line whose SHA equals
  the review's head, with only a blocker-free tail after the SHA (#8157). The
  mirror ``VERDICT: BLOCK`` / ``VERDICT: BLOCKED`` first line is a negative
  statement. Every other ``VERDICT:`` prose is neutral,
  so an automated verdict review states a disposition instead of silently
  superseding an earlier marker from the same login as neutral chatter.

Native APPROVED / CHANGES_REQUESTED / DISMISSED reviews remain a separate path.

PR-body carrier (#4984): the same attestation may instead be one column-zero line in
the pull request description, ``Source review: REVIEW_READY <40-hex head>`` (or
``SOURCE_REVIEW_READY``). The full SHA must equal the candidate head, so a push makes
the line stale by construction. It is read only for a same-repository pull request
whose author association is trusted, which is the population that could already
self-attest with a COMMENT review. It adds a carrier, not a new authority: a native
CHANGES_REQUESTED or a trusted reviewer's current negative review still refuses.
The reason is operational: creating a review is throttled per account ("was submitted
too quickly"), which left reviewed candidates unable to request qualification.

Documented decision (#12814): free prose cannot be enumerated, so the marker line
is an allowlist built from the shapes of real review-of-record tails (full bodies
are fixtures under tools/repo-policy/tests/fixtures/review_bodies). An unfamiliar
tail refuses; a ready review refused for an unusual tail is the safe failure, and
the reviewer re-posts with the plain marker. Fenced blocks cannot hide a
retraction: retraction or blocker text inside a fence refuses. Later body prose is
screened by a best-effort negation list; the closed controls are the marker-line
allowlist and a later native review superseding the comment.
"""

from __future__ import annotations

import argparse
import html
import json
import re
import subprocess
import sys
from typing import Any

READINESS_MARKERS = ("SOURCE_REVIEW_READY", "REVIEW_READY")
# A marker line: the marker alone, or the marker followed by a dash, comma or "for" and
# a tail. The tail is admitted only from a closed vocabulary (see tail_allowed): any word
# outside it refuses, so hedges, conditions and retractions cannot be enumerated away.
POSITIVE_LINE = re.compile(
    r"^ {0,3}(?:disposition:[ \t]*)?(?:SOURCE_REVIEW_READY|REVIEW_READY)"
    r"(?P<tail>(?:[ \t]*[,\u2014\u2013]|[ \t]+-[ \t]|[ \t]+for\b)[^\n]*)?[ \t]*$",
    re.IGNORECASE,
)
# #14728: a readiness marker whose tail names a commit but is outside the closed
# vocabulary is an attempted attestation, not a refusal. It attests nothing, and
# it must not block another login's marker or the description carrier. Only a
# commit-bearing tail is neutral; a tail that states a disposition or carries a
# blocker phrase still refuses.
MARKER_OPEN = re.compile(
    r"^ {0,3}(?:disposition:[ \t]*)?(?:SOURCE_REVIEW_READY|REVIEW_READY)\b",
    re.IGNORECASE,
)
SHA_TOKEN = re.compile(r"(?<![0-9a-f])[0-9a-f]{7,40}(?![0-9a-f])", re.IGNORECASE)
# Vocabulary derived from the first lines and `disposition:` lines of the 11 real
# REVIEW_READY native reviews on merged PRs #12736..#12793, plus connectors. Words that
# can hedge or retract (not, but, if, only, pending, blocked, fix, wait, ...) are absent
# on purpose; "change" is absent too and appears only inside the two literal phrases
# stripped first. An unusual but genuine tail is refused: that is the safe failure.
TAIL_VOCABULARY = frozenset(
    """for the a an and or of to then with by current published diagnostics candidate selected
    installed ordinary final fresh normal landed tree expected exact hash layout head source
    native proof findings integration qualification review complete completed squash protected
    enforcement refresh reconciliation issue subject unchanged gate conversation pr check
    thread snapshot after""".split()
)
TAIL_LITERALS = (
    re.compile(r"\bno[ \t]+admin[ \t]+bypass,?[ \t]+settings[ \t]+change,?[ \t]+release[ \t]+or[ \t]+auto-merge\b", re.IGNORECASE),
    re.compile(r"\bhash-layout[ \t]+change\b", re.IGNORECASE),
)
# Any line that speaks about disposition or readiness state. After the first line,
# such a line is only allowed when it is itself an exact positive line.
# #14755: the prefixed refusal family (``SOURCE_REVIEW_NOT_READY``,
# ``REVIEW_WITHDRAWN``, ...) is a state token too. Without it a line opening with
# one matched no alternative at its start, so the body read as neutral and a
# description carrier admitted the head over that refusal.
STATE_TOKEN = re.compile(
    r"(?:SOURCE_)?REVIEW_(?:READY|INCOMPLETE|BLOCKED|NOT_READY|WITHDRAWN|SUPERSEDED"
    r"|CHANGES_REQUESTED)|REPAIR_REQUIRED"
    r"|NOT_READY|WITHDRAWN|SUPERSEDED|CHANGES_REQUESTED",
    re.IGNORECASE,
)
# #15980 review: a bare BLOCK or INCOMPLETE after a stripped phrase is a
# disposition, but the same word is ordinary prose elsewhere ("the block
# layout", a fenced block, a table row). Scope it to the same-line guard and
# keep it case-sensitive, so only the uppercase token fires.
BARE_STATE_TOKEN = re.compile(r"\b(?:BLOCK|INCOMPLETE)\b")
STATE_MENTION = re.compile(r"disposition|" + STATE_TOKEN.pattern, re.IGNORECASE)
# A line that states a disposition: after optional list (bulleted, numbered or task),
# quote, heading, emphasis or code markers it opens with a ``disposition:`` field or a state token. Only such a line
# after the first one changes what the review says. A state word inside prose, such
# as a backticked quotation of a marker or "the earlier review is superseded", is
# narration and is not read: free text scanning ejected fully green queue entries
# after a whole run (#11566).
# A line that is nothing but a state token, however it is marked up (including
# backticks), still states it. The leading markup includes ordered-list numbers
# (``1.``, ``1)``) and task-list boxes (``[ ]``, ``[x]``).
STATE_LINE_PREFIX = r"^(?:[ \t>*\-+_#~`]|\d{1,9}[.)]|\[[ \txX]?\])*"
# A ``disposition`` field label anywhere on the line (``Final disposition:``, a
# ``| Disposition | ... |`` table row) and a table cell that holds only a state token
# also state one.
# A short field label (at most 61 characters, no backticks, so a quoted
# ``Status: REPAIR_REQUIRED`` inside prose stays narration) whose value is a
# non-positive state token states it too: ``Status: REPAIR_REQUIRED``,
# ``Status (round 2): REPAIR_REQUIRED``, ``Verdict, after review: CHANGES_REQUESTED``,
# ``Status -> REPAIR_REQUIRED``. The separator is a colon (ASCII or fullwidth), an
# arrow or an equals sign. A positive value (``- **Status:** REVIEW_READY``) is not
# matched here, so it stays narration rather than voiding the body (#14653).
NEGATIVE_STATE_TOKEN = (
    r"(?:SOURCE_)?REVIEW_(?:INCOMPLETE|BLOCKED|NOT_READY|WITHDRAWN|SUPERSEDED"
    r"|CHANGES_REQUESTED)|REPAIR_REQUIRED"
    r"|NOT_READY|WITHDRAWN|SUPERSEDED|CHANGES_REQUESTED"
)
LABELLED_STATE_FIELD = (
    STATE_LINE_PREFIX
    + r"[A-Za-z][^:\uff1a\n`]{0,60}?[ \t*_`]*(?::|\uff1a|->|=>|=)[ \t*_`]*(?:"
    + NEGATIVE_STATE_TOKEN
    + r")\b"
)
STATE_LINE = re.compile(
    STATE_LINE_PREFIX
    + r"(?:disposition[ \t*_`]*:|(?:"
    + STATE_TOKEN.pattern
    + r"|"
    + BARE_STATE_TOKEN.pattern
    + r")\b)"
    r"|"
    + STATE_LINE_PREFIX
    + r"(?:"
    + STATE_TOKEN.pattern
    + r"|"
    + BARE_STATE_TOKEN.pattern
    + r")[ \t*_`.:!]*$"
    r"|^.*?\bdisposition[ \t*_`]*[:|]"
    r"|^[ \t]*\|(?:.*\|)?[ \t*_`]*(?:" + STATE_TOKEN.pattern + r")[ \t*_`.]*\|"
    r"|" + LABELLED_STATE_FIELD,
    re.IGNORECASE,
)
# #14603: VERDICT is a typed decision field, not a growing list of blocker words.
# Its whole value must be APPROVE with an optional short or full head SHA. BLOCK,
# ABSTAIN, empty and unrecognized values are all negative. An APPROVE-led value that
# is not exactly that form is neutral: the house marker review ends its verdict line
# with an explanation, and scoring that as a block disarmed the queue. It never
# attests either, so prose cannot carry a positive disposition; a value that also
# names an alternative disposition still refuses. An APPROVE field constrains a
# separate ready marker; it never becomes an attestation carrier itself.
VERDICT_TABLE_LABEL = r"^[ \t]*\|?[ \t*_`]*verdict[ \t*_`]*\|"
VERDICT_TABLE_HEADER = re.compile(VERDICT_TABLE_LABEL, re.IGNORECASE)
# #14592: a GFM table row may omit its trailing pipe, so the value part is the
# whole remainder of the row and is split into cells by ``verdict_table_value``.
# Matching only ``[^|]*|`` made "| Verdict | BLOCK" fall through as neutral prose.
VERDICT_FIELD = re.compile(
    STATE_LINE_PREFIX + r"verdict[ \t*_`]*:[ \t]*(?P<value>.*)$"
    r"|" + VERDICT_TABLE_LABEL + r"(?P<table_row>[^\n]*)$",
    re.IGNORECASE,
)
VERDICT_ROW_CELL_MARKUP = " \t*_`"
POSITIVE_VERDICT_VALUE = re.compile(r"approve(?:[ \t]+[0-9a-f]{7,40})?[ \t]*", re.IGNORECASE)
APPROVE_LED = re.compile(r"approve(?:[ \t]+[0-9a-f]{7,40})?", re.IGNORECASE)
# A second disposition word after APPROVE is a contradiction, not an explanation.
VERDICT_ALTERNATIVE = re.compile(
    r"(?<![a-z])(?:block(?:ed|s|ing)?|abstain|maybe|reject(?:ed|s)?|nack|hold|"
    r"not[ \t_-]*ready|incomplete|no[ \t_-]*go|fail(?:ed|s|ure)?|"
    r"changes?[ \t_-]*requested|repairs?[ \t_-]*required)(?![a-z])",
    re.IGNORECASE,
)
# #14603 review repair: `| Verdict | Notes |` names a column, not a disposition.
# A GFM header row is the row immediately above a delimiter row.
GFM_DELIMITER_ROW = re.compile(
    r"^[ \t]*\|?[ \t]*:?-+:?[ \t]*(?:\|[ \t]*:?-+:?[ \t]*)*\|?[ \t]*$"
)
# #14603 review repair: a `| Verdict | BLOCK |` row above a delimiter row is a
# real verdict, not a column header; dropping it reopened the fail-open carrier
# this grammar closes. A value cell that names a disposition keeps the row.
# #14603 review repair: a Verdict row above a delimiter is a header only when its
# value cell is a known non-disposition column label. An unrecognised value is a
# real verdict and refuses; the closed grammar must not fail open.
VERDICT_TABLE_CELL_LABEL = re.compile(
    r"[\s*_`~>\-]*(?:value|notes?|result|detail|state|status|check|field|"
    r"description|comment)\b",
    re.IGNORECASE,
)
# Retraction and blocker phrases for body prose after the marker (and for fenced text,
# which must not be able to hide one). Best effort: free prose cannot be enumerated, so
# the closed control is the marker line plus later native reviews superseding this one.
# #14592: a verdict field label at the start of a line, after bullet, numbered-list
# or emphasis markup.
VERDICT_LABEL = r"^(?:[\W_]|\d+[.)])*verdict[ \t*_`]*:"
VERDICT_LINE = re.compile(VERDICT_LABEL, re.IGNORECASE)
NEGATION = re.compile(
    r"\bnot[ \t]+(?:yet[ \t]+)?(?:(?:source[ _])?review[ _])?(?:ready|approved|mergeable)\b"
    r"|\bno[ \t]+longer[ \t]+(?:(?:source[ _])?review[ _])?(?:ready|approved|mergeable)\b"
    r"|\b(?:repairs?|changes?|fix(?:es)?)[ \t]+(?:(?:is|are)[ \t]+)?(?:still[ \t]+)?(?:required|needed)\b"
    r"|\bneeds?[ \t]+(?:work|a[ \t]+fix|fix|fixes|repair|changes|rework)\b"
    r"|\b(?:do(?:es)?[ \t]+not(?:[ \t]+yet)?|dont|don't|cannot|can't)[ \t]+(?:merge|approve|ship|land)\b"
    r"|\btake[ \t]+(?:it|that)[ \t]+back\b|\bretract(?:ing|ed|s)?\b|\bwithdr(?:aw|awn|awing)\b"
    r"|\b(?:is|are|remains?|still)[ \t]+blocked\b|\bblocked[ \t]+(?:on|by)\b"
    r"|\bblockers?[ \t]+(?:found|remains?|remaining|open|still|exists?)\b"
    r"|\btests?[ \t]+(?:fail|fails|failed|failing)\b|\bci[ \t]+(?:is[ \t]+)?red\b"
    r"|\b(?:build|ci)[ \t]+(?:is[ \t]+)?(?:still[ \t]+|remains?[ \t]+|continues?[ \t]+to[ \t]+be[ \t]+)?(?:red|broken|failing|fails?)(?![-\w])"
    # #17158: a standalone bare defect line ("The lane fails.", "The suite
    # is broken.") states a live defect for every subject the "still" clause
    # below anchors to, not only build/ci/tests. The hyphen guard keeps
    # idioms such as "CI fail-closed" admitting.
    r"|\b(?:build|tests?|suite|ci|checks?|jobs?|lanes?|runs?|pipeline|workflow|gate|steps?|shards?|matrix|probe|fixture|golden|mutant|assertion)[ \t]+(?:(?:is|are)[ \t]+)?(?:still[ \t]+|remains?[ \t]+|continues?[ \t]+to[ \t]+be[ \t]+)?(?:red|broken|failing|fails?|failed|incomplete)(?![-\w])"
    # #17158/#16211: the same subjects in a bare not-yet-positive form.
    r"|\b(?:build|tests?|suite|ci|checks?|jobs?|lanes?|runs?|pipeline|workflow|gate|steps?|shards?|matrix|probe|fixture|golden|mutant|assertion)[ \t]+(?:is|are)[ \t]+not[ \t]+(?:yet[ \t]+)?(?:green|passing|ready)\b"
    r"|\b(?:build|tests?|suite|ci|checks?|jobs?|lanes?|runs?|pipeline|workflow|gate|steps?|shards?|matrix|probe|fixture|golden|mutant|assertion)[ \t]+(?:has|have)[ \t]+not[ \t]+(?:yet[ \t]+)?passed\b"
    # #15980 review: the widened negated-blocker filler set makes the phrase
    # strippable, so the remainder scan must cover the "still"/"remains"/
    # "continues to" forms that report a live defect. Without these, "No new
    # blocker found. The build still fails." would admit.
    # #15980 review: "still fails" is subject-anchored to build/test-ish
    # subjects, so narration such as "a wrongly gated control still fails" or
    # "a redirect still fails" admits. The other still-forms stay
    # subject-agnostic.
    r"|\b(?:build|tests?|suite|ci|checks?|jobs?|lanes?|runs?|pipeline|workflow|gate|steps?|shards?|matrix|probe|fixture|golden|mutant|assertion)\b[^.;\n]*\bstill[ \t]+fail(?:s|ed|ing)?(?![-\w])\b"
    r"|\bstill[ \t]+(?:wrong|misattributed|disagree(?:s|d|ing)?|red|broken|incomplete|unreadable|reported)\b"
    r"|\bremains?[ \t]+(?:fail(?:s|ed|ing)?|wrong|misattributed|disagree(?:s|d|ing)?|red|broken|incomplete|unreadable|reported)\b"
    r"|\bcontinues?[ \t]+to(?:[ \t]+be)?[ \t]+(?:fail(?:s|ed|ing)?|wrong|misattributed|disagree(?:s|d|ing)?|red|broken|incomplete|unreadable|reported)\b"
    r"|\b(?:a[ \t]+)?fix(?:es)?[ \t]+(?:is|are)?[ \t]*(?:needed|required)\b"
    r"|\bon[ \t]+hold\b|\bhold[ \t]+(?:the[ \t]+)?merge\b|\bchanges[ \t]+requested\b"
    r"|\b(?:never|won't|will[ \t]+not|should[ \t]+not|must[ \t]+not|shouldn't|mustn't)[ \t]+(?:merge|approve|ship|land)\b"
    r"|\bstatus:[ \t]*(?:blocked|not[ \t]+ready|incomplete|rejected)\b|\breview[ \t]+incomplete\b"
    # #14592: the review convention's verdict line. "VERDICT: BLOCK <sha>" after a
    # ready marker is a blocker, though no state token carries the REVIEW_ prefix. The
    # label must open the line (after bullet, numbered-list or emphasis markup), so prose that recalls
    # an earlier verdict is narration; a refusing word anywhere in the value counts,
    # including quoted, bracketed, compound and suffixed forms. A resolved finding
    # ("no blocking findings") is removed first by strip_negated_verdict_word.
    r"|" + VERDICT_LABEL + r".*?(?<![a-z])"
    r"(?:block(?:ed|s|ing)?|reject(?:ed|s)?|nack"
    r"|request(?:ed|s)?[ \t_-]*changes|changes[ \t_-]*requested|repairs?[ \t_-]*required"
    r"|fail(?:ed|s|ure)?|not[ \t_-]*ready|incomplete|no[ \t_-]*go|hold)(?![a-z])"
    r"|^\W*(?:wait|hold|stop|stale|blocked|revoked|superseded|reject(?:ed)?|nack)\b",
    re.IGNORECASE | re.MULTILINE,
)
# #15980 review: the remainder of a stripped negated-blocker phrase must be
# scanned subject-agnostically. NEGATION is a closed enumeration tied to a few
# subjects ("build", "ci", "tests"), so "The suite is incomplete." or "The lane
# fails." slipped through. This predicate matches any subject: a copula plus a
# defect, a bare defect verb, or "is not <positive>". It is used only by
# strip_negated_blocker, so the other NEGATION consumers are unchanged.
REMAINDER_DEFECT = re.compile(
    r"\b(?:is|are|was|were|remains?|becomes?|stays?|looks?|seems?|continues?[ \t]+to[ \t]+be)\b"
    r"[ \t]+(?:still[ \t]+|now[ \t]+|also[ \t]+)?"
    r"(?:red|broken|failing|failed|incomplete|unreadable|reported|missing|absent|empty"
    r"|stuck|stalled|hung|dead|down|unavailable|unreachable|stale|outdated|revoked"
    r"|rejected|nacked|flaky|unstable|blocked|wrong"
    r"|corrupt|invalid|misconfigured|buggy|faulty|defective|unusable|unreliable|problematic)\b"
    r"|\b(?:fails?|failing|failed|breaks?|broke|hangs?|stalls?|times?[ \t]+out"
    r"|crashes?|crashing|crashed|errors?|panics?|aborts?|segfaults?|deadlocks?|regresses?"
    r"|leaks?|throws?|rejects?|prevents?|stops?|halts?|freezes?|corrupts?)\b"
    r"|\b(?:is|are|was|were|remains?|becomes?|stays?|looks?|seems?)\b[ \t]+(?:still[ \t]+)?not[ \t]+(?:yet[ \t]+|fully[ \t]+|quite[ \t]+|actually[ \t]+)?"
    r"(?:ready|green|passing|complete|done|finished|merged|approved|mergeable"
    r"|working|functional|operational|available|reachable|responsive)\b"
    r"|\b(?:has|have|had|did|do|does|is|are|was|were)(?:n't| not)(?:[ \t]+(?:yet|still|fully|quite|actually))?[ \t]+"
    r"(?:(?:been[ \t]+)?(?:passed|pass|run|finished|completed|succeeded|green|passing|complete|done|merged|approved|mergeable"
    r"|tested|verified|reviewed|qualified|checked|validated|confirmed|deployed|released|shipped|landed"
    r"|ready|working|functional|operational|available|reachable|responsive|stable|healthy|correct|valid"
    r"|sound|solid|clean|covered|documented|recorded|noted|described|explained|linked|attached|included)"
    r"|gone[ \t]+green)\b",
    re.IGNORECASE,
)
# #15980 review: three homographs are benign in context. "down to" is a
# remaining-count, "queue/backlog is empty" is a drained queue, and "reported in
# the run log" is a location. They are removed before the defect scan, so a
# second defect in the same sentence still refuses.
BENIGN_REMAINDER = re.compile(
    r"\bdown[ \t]+to\b"
    r"|\bdown[ \t]+for[ \t]+maintenance\b"
    r"|\b(?:queue|backlog|cache)\b[^.;\n]*\bis[ \t]+empty\b"
    r"|\breported[ \t]+in[ \t]+the[ \t]+(?:run[ \t]+log|summary)\b"
    # #15980: the #15525 witness says the hosted lane has not run on this head,
    # which is a fact about coverage, not a defect. The bare "tests have not
    # run" still refuses.
    r"|\bhas[ \t]+not[ \t]+run[ \t]+on[ \t]+this[ \t]+head\b",
    re.IGNORECASE,
)
# #14355: a negated change/repair phrase is not a blocker. "no code change needed"
# and "no changes needed" describe resolved work, not a required repair. The
# filler set is closed so an unrelated "no findings and code change needed" is
# not swallowed. The phrase is stripped only when it ends a sentence and no
# preceding cue refutes it; the rest of the line is then scanned separately, so
# "no code change needed. The build is red." still refuses.
NEGATED_CHANGE = re.compile(
    r"\b(?:no|without)\b[ \t]+"
    r"(?:(?:a|an|any|further|code|source|production"
    # #16193: subject words seen in real resolved-work statements, such as
    # "so no cache version change is needed." The set stays closed.
    r"|cache|version|test|docs?|config|fixtures?|workflow|schema|api|public"
    r"|breaking|behaviou?r|logic)[ \t]+){0,2}"
    r"(?:repairs?|changes?|fix(?:es)?)\b[ \t]+"
    r"(?:(?:is|are)[ \t]+)?(?:still[ \t]+)?(?:required|needed)\b",
    re.IGNORECASE,
)
# Sentence position: the phrase is followed by '.', '!' or ';' (or the line ends).
NEGATED_CHANGE_TAIL = re.compile(r"^[ \t]*(?:[.!;]|$)")
# #8157/#14355: a negated blocker phrase reports a resolved finding, not a
# blocker. "No source blocker found." and "no source blockers remain" say that
# nothing blocks, so they must not veto the same reviewer's attestation. The
# filler set is closed and the phrase is stripped only in sentence position with
# no refuting cue, exactly like NEGATED_CHANGE; a later blocker sentence
# ("The build is red.") or a same-line continuation ("but the fixture is still
# wrong") still refuses.
NEGATED_BLOCKER = re.compile(
    r"\b(?:no|without)\b[ \t]+"
    r"(?:(?:a|an|any|new|further|other|additional|source|code|production|open|remaining|unresolved|known|outstanding)[ \t]+){0,3}"
    r"(?:blockers?|blocking[ \t]+findings?)\b[ \t]+"
    r"(?:found|remain|remains|remaining|open|exists?)\b",
    re.IGNORECASE,
)
# A recognized cue that refutes a negated change phrase, so it is not resolved
# work. The cue may sit anywhere earlier in the same sentence; a cue in a prior
# sentence does not reach across the '.' or ';'. The same cue set is checked
# after the phrase, but only when the remainder actually refutes it (see
# REFUTATION_AFTER), so "Nothing is wrong." is not a refutation. The set is a
# closed enumeration; a phrasing outside it is not detected.
REFUTATION_CUE = re.compile(
    r"\b(?:not[ \t]+true|untrue|false|incorrect|not[ \t]+the[ \t]+case"
    r"|isn't|is[ \t]+not|it's[ \t]+not|it[ \t]+is[ \t]+not"
    r"|not[ \t]+accurate|not[ \t]+correct|not[ \t]+right"
    r"|no[ \t]+truth[ \t]+to|a[ \t]+lie|wrong[ \t]+to[ \t]+say|wrong[ \t]+to[ \t]+claim"
    r"|would[ \t]+be[ \t]+wrong[ \t]+to|disagree|disagrees|disagreed"
    r"|(?:i|we)[ \t]+(?:don't|do[ \t]+not)[ \t]+believe|(?:i|we)[ \t]+doubt"
    r"|nobody[ \t]+could[ \t]+say|cannot[ \t]+say|can't[ \t]+say|deny|denies|denied)\b",
    re.IGNORECASE,
)
REFUTES_NEGATION = re.compile(
    REFUTATION_CUE.pattern + r"[^.;\n]*$",
    re.IGNORECASE,
)
# A refutation after the phrase counts only when the remainder starts with a
# demonstrative/pronoun subject ("That is false", "It is a lie", "I deny it"),
# a demonstrative plus a short noun ("That claim is false", "The above is
# false"), or the cue itself ("Incorrect.", "Wrong.", "Not so."). Ordinary
# prose that merely contains a cue word ("Nothing is wrong", "The wrong file")
# does not.
REFUTATION_AFTER = re.compile(
    # #15980 review: a leading run of Markdown emphasis, quote or bullet markers
    # is formatting, not content. `normalize_body` strips `**`/`__` but not
    # single `*`/`_`, so "*That is false.*" must refute exactly like "That is
    # false."; the same holds for a `>` quote, `~~` strike and `-` bullet.
    r"^[ \t]*[.!;]?[ \t]*[*_>~-]*[ \t]*"
    r"(?:"
    r"(?:that|this|it|i)\b[ \t]*(?:is|'s|\u2019s|am|was|are)?[ \t]*"
    r"(?:not[ \t]+(?:true|correct|so|the[ \t]+case|accurate|right)|false|incorrect|wrong|a[ \t]+lie|untrue|denied|deny)"
    r"|(?:that|this)[ \t]+(?:claim|statement|assertion|report|summary|finding|comment|review)\b[ \t]*(?:is|'s|\u2019s|was|are)?[ \t]*"
    r"(?:not[ \t]+(?:true|correct|so|the[ \t]+case|accurate|right)|false|incorrect|wrong|a[ \t]+lie|untrue)"
    r"|the[ \t]+(?:above|statement|claim|assertion|report|summary|finding|comment|review)\b[ \t]*(?:is|'s|\u2019s|was|are)?[ \t]*"
    r"(?:not[ \t]+(?:true|correct|so|the[ \t]+case|accurate|right)|false|incorrect|wrong|a[ \t]+lie|untrue)"
    r"|(?:that|this|it)\b[ \t]*(?:is|are|was)n['\u2019]t[ \t]+(?:true|correct|so|the[ \t]+case|accurate|right)"
    r"|(?:incorrect|wrong|not[ \t]+(?:so|true|correct|the[ \t]+case|accurate|right)|false|untrue|a[ \t]+lie)\b"
    r")",
    re.IGNORECASE,
)
FENCE_OPEN = re.compile(r"^ {0,3}(`{3,}|~{3,})")
HTML_COMMENT = re.compile(r"<!--.*?-->", re.DOTALL)
DECISIVE_STATES = frozenset({"APPROVED", "CHANGES_REQUESTED", "DISMISSED"})
# #14728 review: a native review that withdraws a login's earlier stance. A marker
# COMMENT posted before the withdrawal does not speak for that login afterwards.
SUPERSEDING_STATES = frozenset({"CHANGES_REQUESTED", "DISMISSED"})
TRUSTED_ASSOCIATIONS = frozenset({"OWNER", "MEMBER", "COLLABORATOR"})


# PR-body carrier. Any column-zero line that starts with this field name and has a
# value must be exactly the positive form; an empty value is the unfilled template.
BODY_FIELD = re.compile(r"^source review:[ \t]*(?P<value>.*?)[ \t]*$", re.IGNORECASE)
BODY_FIELD_VALUE = re.compile(r"^(?:SOURCE_REVIEW_READY|REVIEW_READY) (?P<sha>[0-9a-f]{40})$")
# A blockquote paragraph can continue at column zero, even in an indented
# list. Only one space belongs to the final quote prefix. Keep the rest so
# indented text cannot masquerade as a heading that ends the quote (#8157).
BODY_LIST_ITEM = r"(?:[-+*]|\d{1,9}[.)]) +"
BODY_QUOTE = re.compile(rf"^ *(?:{BODY_LIST_ITEM})*> ?(.*)")
BODY_FENCE = re.compile(rf"^ *(?:{BODY_LIST_ITEM}|> *)*" + r"(`{3,}|~{3,})(.*)")
BODY_EXAMPLE_OPEN = re.compile(r" *<(blockquote|pre|code)(?: [^>]*)?(?:>|$)", re.IGNORECASE)
BODY_EXAMPLE_CLOSE = re.compile(r"[^`\\<]*</(blockquote|pre|code) *>", re.IGNORECASE)
BODY_QUOTE_BREAK = re.compile(r"^ {0,3}(?:#{1,6}(?: |$)|-{3,} *$)")
BODY_FENCED_STATE = re.compile(rf"\b(?:{STATE_TOKEN.pattern})\b", re.IGNORECASE)
BODY_WORD_GAP = r"[*_`~]*[ \t]+[*_`~]*"
BODY_RETRACTION = (
    rf"(?:not(?:{BODY_WORD_GAP}yet)?|no{BODY_WORD_GAP}longer)"
    rf"{BODY_WORD_GAP}(?:{'|'.join(READINESS_MARKERS)})"
)
# A second, competing state field in the description. A ``disposition:`` or
# ``VERDICT:`` line, or a first-cell ``Verdict`` table row, is ambiguous whatever
# its value and however it is quoted, listed, emphasised or fenced, so it attests
# nothing. Other field shapes match the review side's state lines (#11566): a
# ``disposition`` label after list/quote/emphasis markup or later in the line, and a
# table row with a cell that holds only a state token. A marked-up filled
# source-review field, a leading state token or a directly negated readiness
# marker also competes. Do not search for those tokens inside ordinary prose.
BODY_COMPETING_FIELD = re.compile(
    STATE_LINE_PREFIX
    + r"(?:(?:disposition|verdict)[ \t*_`]*:"
    + r'|(?:\{.*?)?"disposition"[ \t]*:'
    + r"|source review[ \t*_`]*:[ \t]*\S"
    # An underscore can close emphasis. Check the word boundary after
    # it, so "_REPAIR_REQUIRED_ now" competes and "REVIEW_READY_INPUT" does not.
    + rf"|(?:{STATE_TOKEN.pattern}|{BODY_RETRACTION})_*\b)"
    + r"|^.*?\bdisposition[ \t*_`]*[:|]"
    + r"|"
    + VERDICT_TABLE_LABEL
    + r"|^[ \t]*\|(?:.*\|)?[ \t*_`]*(?:"
    + STATE_TOKEN.pattern
    + r")[ \t*_`.]*\|",
    re.IGNORECASE,
)


def normalize_body(body: str) -> str:
    text = (body or "").replace("\r\n", "\n").replace("\r", "\n")
    text = html.unescape(text).replace("\u2019", "'").replace("\u2018", "'")
    text = re.sub(r"[^\S\n]", " ", text)  # nbsp and other unicode spaces
    return text.replace("**", "").replace("__", "")


def split_body(
    body: str, *, keep_fence_breaks: bool = False
) -> tuple[list[str], list[str]] | None:
    """Return (visible lines, fenced lines); HTML comments are dropped.

    Returns ``None`` when the body is structurally ambiguous (unclosed fence or
    unclosed HTML comment); callers must refuse.
    """
    text = HTML_COMMENT.sub("", normalize_body(body))
    if "<!--" in text:
        return None
    visible: list[str] = []
    fenced: list[str] = []
    fence: tuple[str, int] | None = None
    for line in text.split("\n"):
        if fence is not None:
            char, size = fence
            if re.fullmatch(rf"^ {{0,3}}{re.escape(char)}{{{size},}}[ \t]*$", line):
                fence = None
            else:
                fenced.append(line)
            continue
        match = FENCE_OPEN.match(line)
        if match:
            fence = (match.group(1)[0], len(match.group(1)))
            if keep_fence_breaks:
                visible.append("")  # a fenced block ends a quoted paragraph
            continue
        visible.append(line)
    if fence is not None:
        return None
    return visible, fenced


def tail_allowed(tail: str) -> bool:
    """Whether a marker-line tail uses only the closed vocabulary."""
    text = tail
    for literal in TAIL_LITERALS:
        text = literal.sub(" ", text)
    # ASCII charset gate: any other character (CJK, emoji, "?", "!") refuses. The
    # leading em/en dash is the only non-ASCII character a real tail uses.
    if not re.fullmatch(r"[A-Za-z0-9 \t,.;:\-`'()/_\u2014\u2013]*", text):
        return False
    previous = ""
    for word in re.findall(r"[A-Za-z0-9]+", text):
        lowered = word.lower()
        if re.fullmatch(r"[0-9a-f]{7,40}", lowered):
            if previous != "head":  # a commit sha, only as "head <sha>"
                return False
        elif lowered not in TAIL_VOCABULARY:
            return False
        previous = lowered
    return True


def positive_line(line: str) -> bool:
    """Whether ``line`` is a marker line whose tail stays inside the vocabulary."""
    match = POSITIVE_LINE.match(normalize_body(line))
    if match is None:
        return False
    tail = match.group("tail") or ""
    return not STATE_TOKEN.search(tail) and tail_allowed(tail)


def verdict_table_value(row: str) -> str:
    """The value cell of a recognized Verdict row, or an ambiguous marker.

    #14592: the row is read as cells, not as "everything up to the next pipe", so
    the trailing pipe is optional and an extra non-empty value cell cannot be
    ignored. ``"| APPROVE <sha> |"`` yields one cell; ``"| BLOCK"`` yields one cell;
    ``"| APPROVE <sha> | BLOCK |"`` yields two, which is ambiguous whatever the
    cells say. The caller treats a cell list that is not exactly one entry as
    negative, so an ambiguous row never reads as a positive verdict.
    """
    cells = [cell.strip(VERDICT_ROW_CELL_MARKUP) for cell in row.split("|")]
    while cells and not cells[-1]:
        cells.pop()
    if len(cells) != 1:
        return ""
    return cells[0]


def verdict_disposition(line: str) -> bool | None:
    """Return an explicit verdict's disposition, or None when the line has no field.

    #14603 review repair: an APPROVE-led value that is not exactly APPROVE with an
    optional head SHA is neutral. It cannot attest, and it must not veto another
    carrier: the house marker review explains itself on the verdict line. A value
    that also names an alternative disposition is a contradiction and refuses.
    """
    match = VERDICT_FIELD.match(normalize_body(line))
    if match is None:
        return None
    value = match.group("value")
    if value is None:
        value = verdict_table_value(match.group("table_row"))
    stripped = value.strip()
    if POSITIVE_VERDICT_VALUE.fullmatch(stripped) is not None:
        return True
    approve = APPROVE_LED.match(stripped)
    if approve is None:
        return False
    remainder = _strip_negated_verdict_words(stripped[approve.end() :])
    # #15980 review: strip the resolved negated phrases before the alternative
    # scan, so "no source blocking findings found" is not read as "blocking".
    # Both scans then read the same stripped text.
    remainder = strip_negated_blocker(strip_negated_change(remainder))
    if VERDICT_ALTERNATIVE.search(remainder) is not None:
        return False
    if NEGATION.search(remainder) is not None:
        return False
    return None


def verdict_row_is_label(line: str) -> bool:
    """Whether a ``| Verdict | ... |`` row's value cell is a known column label."""
    cells = [
        cell.strip(VERDICT_ROW_CELL_MARKUP)
        for cell in line.strip().strip("|").split("|")
    ]
    values = [cell for cell in cells[1:] if cell]
    return (
        len(values) == 1
        and VERDICT_TABLE_CELL_LABEL.fullmatch(values[0]) is not None
    )


def verdict_table_header(lines: list[str], index: int) -> bool:
    """Whether ``lines[index]`` is a table header row, not a verdict.

    #14603 review repair: ``| Verdict | Notes |`` above a GFM delimiter row names a
    column. Only a known non-disposition label is a header; an unrecognised value
    (``Needs work``, ``Denied``, ``NO``) is a real verdict and refuses.
    """
    normalized = normalize_body(lines[index])
    if VERDICT_TABLE_HEADER.match(normalized) is None:
        return False
    if not verdict_row_is_label(normalized):
        return False
    return index + 1 < len(lines) and GFM_DELIMITER_ROW.match(lines[index + 1]) is not None


def without_verdict_table_headers(lines: list[str]) -> list[str]:
    """Drop ``Verdict`` column header rows, which state no disposition."""
    return [
        line for index, line in enumerate(lines) if not verdict_table_header(lines, index)
    ]


MARKER_NEUTRAL_TAIL = re.compile(
    r"[\s*_`~>\-]*(?:head[\s*_`~>\-]+)?[0-9a-f]{7,40}[\s*_`~>\-]*",
    re.IGNORECASE,
)


def marker_line_neutral(line: str) -> bool:
    """Whether ``line`` is a mis-formatted positive marker: no attestation, no refusal.

    #14728: ``REVIEW_READY <sha>``, ``REVIEW_READY - <sha>`` and ``REVIEW_READY
    head <sha>`` are attempts to attest. Scoring them as a negative let one
    login's formatting mistake block every other carrier, including a correct
    marker and the description line. Only a tail that is nothing but a commit
    reference is neutral; a tail that states a disposition, carries a blocker
    phrase or adds any other word still refuses.
    """
    normalized = normalize_body(line)
    match = MARKER_OPEN.match(normalized)
    if match is None or positive_line(line):
        return False
    tail = normalized[match.end() :]
    if STATE_TOKEN.search(tail) or negation_hit(line):
        return False
    # The tail must be nothing but a commit reference. Extracting ASCII words
    # dropped an emoji, so `REVIEW_READY <sha> ❌` read as neutral and
    # neither attested nor refused. Any character outside the separator set
    # now fails the match, so the body falls through to the negative scan.
    return MARKER_NEUTRAL_TAIL.fullmatch(tail) is not None


# #8157 VERDICT carrier: only a column-zero first line in the observed verdict
# form states a disposition. APPROVE must name the full head SHA; the observed
# tail after it (``— no blocking findings on this head.``) attests only when it
# carries no state token or blocker text. BLOCK/BLOCKED may name a short or
# full SHA and may carry its reason on the same line. Any other VERDICT value
# or SHA shape is neutral: it neither attests nor vetoes.
VERDICT_APPROVE_LINE = re.compile(
    r"^VERDICT:[ \t]+APPROVE[ \t]+([0-9a-f]{40})(?P<tail>.*)$", re.IGNORECASE
)
VERDICT_BLOCK_LINE = re.compile(
    r"^VERDICT:[ \t]+BLOCK(?:ED)?(?![A-Za-z])"
    r"(?:[ \t]+([0-9a-f]{7,40}))?(?:[ \t]*[,\u2014\u2013-].*)?[ \t]*$",
    re.IGNORECASE,
)
# A verdict tail that conditions the approval attests nothing: the observed
# benign tail states a present fact ("no blocking findings on this head"),
# while a hedge defers the disposition to a future event or review.
VERDICT_TAIL_HEDGE = re.compile(
    r"\b(?:pending|awaiting|subject[ \t]+to|conditional(?:ly)?|provisional(?:ly)?"
    r"|if|once|until|after|before|when|provided|tbd|wip)\b",
    re.IGNORECASE,
)


def _verdict_first_line(body: str) -> tuple[str, str | None] | None:
    """The VERDICT carrier on the first substantive line, if any."""
    parts = split_body(body)
    if parts is None:
        return None
    visible, _fenced = parts
    substantive = [line for line in visible if line.strip()]
    if not substantive:
        return None
    line = substantive[0]
    approve = VERDICT_APPROVE_LINE.match(line)
    if approve is not None:
        tail = approve.group("tail")
        # A 41st hex character or glued prose is not the observed form.
        if tail and tail[0] not in " \t,.;:\u2014\u2013-":
            return None
        if STATE_TOKEN.search(tail) or negation_hit(line) or VERDICT_TAIL_HEDGE.search(tail):
            return None
        return ("approve", approve.group(1))
    block = VERDICT_BLOCK_LINE.match(line)
    if block is not None:
        return ("block", block.group(1))
    return None


def comment_body_verdict_ready(body: str, head: str) -> bool:
    """Whether the body is a VERDICT: APPROVE carrier for exactly ``head``.

    The later-line and fenced-text screening is the marker screening: a carrier
    contradicted later in its own body attests nothing.
    """
    verdict = _verdict_first_line(body)
    if verdict is None or verdict != ("approve", head):
        return False
    parts = split_body(body)
    if parts is None:
        return False
    visible, fenced = parts
    # #14929: a ``| Verdict | Notes |`` header row above a delimiter row names a
    # column, as the marker carrier already reads it; it states no disposition.
    visible = without_verdict_table_headers(visible)
    fenced = without_verdict_table_headers(fenced)
    substantive = [line for line in visible if line.strip()]
    if any(
            STATE_TOKEN.search(line)
            or BARE_STATE_TOKEN.search(line)
            or negation_hit(line)
            for line in fenced
        ):
        return False
    return all(
        positive_line(line)
        or not (STATE_LINE.match(line) or negation_hit(line))
        for line in substantive[1:]
    )


def comment_body_verdict_negative(body: str) -> bool:
    """Whether the body's first line is a VERDICT: BLOCK/BLOCKED carrier."""
    verdict = _verdict_first_line(body)
    return verdict is not None and verdict[0] == "block"


# #15980 review: a quoted claim is a citation, not the reviewer's own resolved
# finding. A phrase that sits inside a quotation (or on a blockquote line) is
# never stripped, so a refutation of the quoted claim still refuses. The check
# is deliberately conservative: it looks only at the character before the
# phrase, so an unbalanced quote and an apostrophe form also refuse, matching
# main's current reading.
QUOTE_CHARS = "'\"`\u2018\u2019\u201c\u201d"


def _quoted_or_blockquoted(before: str) -> bool:
    stripped = before.rstrip()
    if stripped and stripped[-1] in QUOTE_CHARS:
        return True
    return before.lstrip().startswith(">")


def strip_negated_change(line: str) -> str:
    """Remove a negated change/repair phrase only when it is resolved work.

    #14355: the phrase is stripped only when it ends a sentence, no preceding
    cue refutes it, and the remainder of the line carries no refutation cue.
    A refuted or followed-by-blocker phrase stays in place, so the blocker scan
    still refuses it.
    """

    def replace(match: re.Match[str]) -> str:
        before = line[: match.start()]
        after = line[match.end() :]
        # #15980 review: a quoted or blockquoted phrase is a citation, not the
        # reviewer's own resolved finding, so it is never stripped.
        if _quoted_or_blockquoted(before):
            return match.group(0)
        # #15980 review: a state token later on the same line is a disposition,
        # not a resolved finding. Stripping the phrase would hide it from the
        # line-anchored state scan, so keep the phrase in place.
        if STATE_TOKEN.search(after) or BARE_STATE_TOKEN.search(after):
            return match.group(0)
        # #14355: a cue only refutes the phrase in its own clause. A comma
        # resets the clause, so "The Devin thread was a false positive, no code
        # change needed." is resolved work, not a refutation.
        before_clause = before.rsplit(",", 1)[-1]
        # The pinned no-change declarations describe a clean result or reviewer
        # availability. Exempt only their complete tails so later defects count.
        reviewed_tail = after.strip().casefold() in {
            ". nothing is wrong.",
            ". gemini isn't available.",
        }
        if (
            NEGATED_CHANGE_TAIL.match(after)
            and not REFUTES_NEGATION.search(before_clause)
            and not REFUTATION_AFTER.search(after)
            and (reviewed_tail or not REMAINDER_DEFECT.search(after))
        ):
            return " "
        return match.group(0)

    return NEGATED_CHANGE.sub(replace, line)


def strip_negated_blocker(line: str) -> str:
    """Remove a negated blocker phrase only when it reports a resolved finding.

    #8157: "No source blocker found." says nothing blocks, so it must not veto
    the same reviewer's attestation. The phrase is stripped only when it ends a
    sentence, no preceding cue refutes it, and the remainder carries no
    refutation cue. "No source blocker found. The build is red." keeps its
    second sentence, and a same-line continuation after a comma is not a
    sentence end, so both still refuse.
    """

    def replace(match: re.Match[str]) -> str:
        before = line[: match.start()]
        after = line[match.end() :]
        # #15980 review: a quoted or blockquoted phrase is a citation, not the
        # reviewer's own resolved finding, so it is never stripped.
        if _quoted_or_blockquoted(before):
            return match.group(0)
        # #15980 review: a state token later on the same line is a disposition,
        # not a resolved finding. Stripping the phrase would hide it from the
        # line-anchored state scan, so keep the phrase in place.
        if STATE_TOKEN.search(after) or BARE_STATE_TOKEN.search(after):
            return match.group(0)
        before_clause = before.rsplit(",", 1)[-1]
        # #15980 review: the property form. Strip the negated phrase only when
        # the rest of the sentence carries no defect predicate at all, so a
        # live defect in any form keeps the phrase and refuses. REMAINDER_DEFECT
        # is subject-agnostic, so "The suite is incomplete." and "The lane
        # fails." are caught as well as the build/CI forms. The three benign
        # homographs are removed first, so a second defect still refuses.
        remaining = BENIGN_REMAINDER.sub(" ", after)
        if (
            NEGATED_CHANGE_TAIL.match(after)
            and not REFUTES_NEGATION.search(before_clause)
            and not REFUTATION_AFTER.search(after)
            and not REMAINDER_DEFECT.search(remaining)
        ):
            return " "
        return match.group(0)

    return NEGATED_BLOCKER.sub(replace, line)


# #14592: on a verdict line, "no blocking findings", "no `block` remains",
# "non-blocking" and "no failures" are resolved findings. Only spacing, emphasis
# or inline-code markup, or one bare hyphen, may separate the negator from the
# word; a clause or alternative delimiter ("no; BLOCK", "no / BLOCK") does not.
NEGATED_VERDICT_WORD = re.compile(
    r"(?<![a-z])(?:no|non|not)(?:[ \t*_`~]*|-)(?:block(?:ed|s|ing)?|fail(?:ed|s|ures?)?)(?![a-z])",
    re.IGNORECASE,
)
SENTENCE_END = re.compile(r"[.!;]")


def _strip_negated_verdict_words(text: str) -> str:
    """Remove resolved negated findings from ``text`` unless they are refuted."""

    def replace(match: re.Match[str]) -> str:
        before_clause = text[: match.start()].rsplit(",", 1)[-1]
        after = text[match.end() :]
        end = SENTENCE_END.search(after)
        next_sentence = after[end.start() :] if end else ""
        if REFUTES_NEGATION.search(before_clause) or REFUTATION_AFTER.search(next_sentence):
            return match.group(0)
        return " "

    return NEGATED_VERDICT_WORD.sub(replace, text)


def strip_negated_verdict_word(line: str) -> str:
    """Remove a resolved negated finding from a verdict line unless it is refuted.

    #14592: the same refutation rules as negated change phrases apply. A cue
    earlier in the clause ("it is false that no block remains") or a refutation
    opening the next sentence ("no block remains. That is false.") keeps the
    word, so the verdict scan still refuses it.
    """
    if not VERDICT_LINE.match(line):
        return line
    return _strip_negated_verdict_words(line)


def negation_hit(line: str) -> bool:
    """Whether ``line`` carries a blocker phrase outside a negated change phrase.

    #14355: "no code change needed" is a resolved-work statement, not a blocker.
    Only an unrefuted statement-position phrase is removed, so a genuine blocker
    elsewhere on the same line still refuses.
    """
    verdict = verdict_disposition(line)
    if verdict is not None:
        return not verdict
    # #14592 landed after this branch: keep its resolved-negating-verdict-word scan
    # for lines that are not recognized verdict fields.
    return bool(
        NEGATION.search(
            strip_negated_verdict_word(
                strip_negated_blocker(strip_negated_change(line))
            )
        )
    )


def comment_body_ready(body: str) -> bool:
    """Whether a COMMENT review body carries a current positive source disposition.

    The first substantive line must be a marker line with an allowed tail. Any later
    line that states a disposition (see STATE_LINE) must itself be a positive line;
    retraction or blocker text refuses on later lines and inside fenced blocks.
    """
    parts = split_body(body)
    if parts is None:
        return False
    visible, fenced = parts
    visible = without_verdict_table_headers(visible)
    fenced = without_verdict_table_headers(fenced)
    substantive = [line for line in visible if line.strip()]
    if not substantive or not positive_line(substantive[0]):
        return False
    if any(
            STATE_TOKEN.search(line)
            or BARE_STATE_TOKEN.search(line)
            or negation_hit(line)
            for line in fenced
        ):
        return False
    first_seen = False
    for line in visible:
        if not line.strip():
            continue
        if not first_seen:
            first_seen = True
            continue
        verdict = verdict_disposition(line)
        if verdict is not None:
            if not verdict:
                return False
        elif not positive_line(line) and (STATE_LINE.match(line) or negation_hit(line)):
            return False
    return True


def comment_body_negative(body: str) -> bool:
    """Whether a COMMENT body states a disposition without being exactly positive.

    Ordinary chatter with no state mention is neutral. Structurally ambiguous bodies
    count as negative so they can never silently drop a refusal. A mis-formatted
    positive marker is neutral only when nothing follows it but allowlisted chatter
    (#14728): on its own it attests nothing and must not block another carrier, but
    any other prose after it keeps the negative reading, so a retraction still vetoes.
    """
    if comment_body_ready(body):
        return False
    parts = split_body(body)
    if parts is None:
        return True
    visible, fenced = parts
    visible = without_verdict_table_headers(visible)
    fenced = without_verdict_table_headers(fenced)
    substantive = [line for line in visible if line.strip()]
    neutral_first = bool(substantive) and marker_line_neutral(substantive[0])
    first_index = next(
        (index for index, line in enumerate(visible) if line.strip()), None
    )
    # A prose line that names a state and retracts or blocks it still speaks: another
    # reviewer's "the earlier REVIEW_READY is withdrawn" must not read as chatter.
    for index, line in enumerate(visible):
        if neutral_first and index == first_index:
            continue
        if (
            verdict_disposition(line) is False
            or STATE_LINE.match(line)
            or (STATE_MENTION.search(line) and negation_hit(line))
        ):
            return True
    # #14728 review: a mis-formatted marker is neutral only when the body says
    # nothing else. Any other prose after it keeps main's negative reading, so a
    # retraction ("REVIEW_READY <sha>" then "The evidence is weak.") still vetoes
    # instead of falling through to the description carrier.
    if neutral_first:
        remainder = [line.strip() for line in visible[first_index + 1 :] if line.strip()]
        if remainder:
            if len(remainder) != 1:
                return True
            tail = remainder[0]
            if not (
                tail.lower() in CHATTER_BODIES
                or EXACT_HEAD_REVIEW.fullmatch(tail) is not None
            ):
                return True
    # #14728: a mis-formatted marker followed by a plain-English blocker is a
    # stated negative, as main already reads it; only a body with no blocker is
    # neutral chatter.
    if neutral_first and any(negation_hit(line) for line in visible if line.strip()):
        return True
    return any(
            STATE_TOKEN.search(line)
            or BARE_STATE_TOKEN.search(line)
            or negation_hit(line)
            for line in fenced
        )


# #14728: the objection space cannot be enumerated, so a later same-login body
# supersedes the earlier statement by default. Only this small allowlist of
# recognised benign chatter preserves it; an empty body is chatter too.
CHATTER_BODIES = frozenset({"thanks, will look.", "no code change needed."})
EXACT_HEAD_REVIEW = re.compile(
    r"exact-head review \(head [0-9a-f]{7,40}\)", re.IGNORECASE
)


def comment_body_chatter(body: str) -> bool:
    """Whether a body is recognised benign chatter that does not supersede a marker."""
    parts = split_body(body)
    if parts is None:
        return False
    visible, fenced = parts
    if any(line.strip() for line in fenced):
        return False
    substantive = [line.strip() for line in visible if line.strip()]
    if not substantive:
        return True
    if len(substantive) != 1:
        return False
    line = substantive[0]
    return (
        line.lower() in CHATTER_BODIES
        or EXACT_HEAD_REVIEW.fullmatch(line) is not None
    )


def description_context_is_clear(body: str) -> bool:
    """Check the boundaries lost when split_body drops fences and comments.

    A quoted paragraph may include an unprefixed field. A fence can itself
    sit inside a list or quote, and HTML comments inside it are literal code.
    This check can only disqualify a description, never supply a marker.
    """
    # Block structure uses the original punctuation and four-column tabs.
    # Normalizing emphasis or entities first can turn quoted text into a
    # heading or rule. Only normalize the fields and tokens we read.
    raw = body.replace("\r\n", "\n").replace("\r", "\n").expandtabs(4)
    lines = iter(raw.split("\n"))
    fence = None
    quoted = False
    example_tags: list[str] = []
    for line in lines:
        if fence is not None:
            closer = BODY_FENCE.match(line)
            if closer and closer.group(1).startswith(fence) and not closer.group(2).strip():
                fence = None
            elif BODY_FENCED_STATE.search(normalize_body(line)):
                return False
            continue
        while "<!--" in line:
            before, _, tail = line.partition("<!--")
            while "-->" not in tail:
                tail = next(lines, None)
                if tail is None:
                    return False
            line = before + tail.partition("-->")[2]
        quote = BODY_QUOTE.match(line)
        text = quote.group(1) if quote else line
        opener = BODY_FENCE.match(line)
        if opener:
            fence = opener.group(1)
            # Recognize nested code examples conservatively, but only an
            # actual block opener may end a quoted paragraph. Four spaces
            # after a quote prefix can still be a paragraph continuation.
            if FENCE_OPEN.match(text):
                quoted = False
            elif quote:
                quoted = True
            continue
        if not text.strip(" ") or BODY_QUOTE_BREAK.match(text):
            quoted = False
        elif quote:
            quoted = True
        # A literal example can span blank lines. Only read leading or
        # adjacent openers (including a split tag), and a matching closer
        # after plain text. An inline code example must not open or close it.
        offset = 0
        while offset < len(line):
            tag = BODY_EXAMPLE_OPEN.match(line, offset)
            if tag:
                example_tags.append(tag.group(1).lower())
            elif example_tags:
                tag = BODY_EXAMPLE_CLOSE.match(line, offset)
                if not tag or tag.group(1).lower() != example_tags[-1]:
                    break
                example_tags.pop()
            else:
                break
            offset = tag.end()
        if quoted or example_tags:
            for normalized in normalize_body(line).split("\n"):
                field = BODY_FIELD.match(normalized)
                if field and field.group("value"):
                    return False
    return fence is None


def body_attests_head(body: str, head: str) -> bool:
    """Whether a pull request description carries the exact-head attestation line.

    Exactly one filled ``Source review:`` line may exist outside fences and HTML
    comments, its value must be a marker, one space and the full lowercase head SHA,
    and no fenced ``Source review:`` line may exist to be mistaken for it.
    """
    if not re.fullmatch(r"[0-9a-f]{40}", head or ""):
        return False
    parts = split_body(body, keep_fence_breaks=True)
    if parts is None:
        return False
    visible, fenced = parts
    visible = without_verdict_table_headers(visible)
    fenced = without_verdict_table_headers(fenced)
    if any(
        BODY_FIELD.match(line.strip())
        or BODY_COMPETING_FIELD.match(line)
        or BODY_FENCED_STATE.search(line)
        for line in fenced
    ):
        return False
    values = []
    for line in visible:
        match = BODY_FIELD.match(line)
        if match is None:
            if BODY_COMPETING_FIELD.match(line):
                return False
        elif match.group("value"):
            values.append(match.group("value"))
    if len(values) != 1:
        return False
    match = BODY_FIELD_VALUE.match(values[0])
    if match is None or match.group("sha") != head:
        return False
    return description_context_is_clear(body)


def pull_allows_source_attestation(pull: dict[str, Any] | None, *, head: str) -> bool:
    """Whether the pull request itself carries a trusted exact-head attestation."""
    if not isinstance(pull, dict):
        return False
    if str(pull.get("author_association") or "").upper() not in TRUSTED_ASSOCIATIONS:
        return False
    head_ref = pull.get("head") if isinstance(pull.get("head"), dict) else {}
    base_ref = pull.get("base") if isinstance(pull.get("base"), dict) else {}
    head_repo = str((head_ref.get("repo") or {}).get("full_name") or "")
    base_repo = str((base_ref.get("repo") or {}).get("full_name") or "")
    if not head_repo or head_repo != base_repo:
        return False
    # The live head must be the head being admitted: a description written for an
    # earlier head never attests a later one.
    if str(head_ref.get("sha") or "") != head:
        return False
    return body_attests_head(str(pull.get("body") or ""), head)


class _InvalidReviewId(ValueError):
    """Ordering requires a numeric ID. Never substitute an order on conversion failure."""


def _order(review: dict[str, Any]) -> tuple[str, int]:
    try:
        return (str(review.get("submitted_at") or ""), int(review.get("id") or 0))
    except (TypeError, ValueError, OverflowError) as exc:
        raise _InvalidReviewId("cannot order reviews (review ID unavailable)") from exc


def _trusted(review: dict[str, Any]) -> bool:
    return str(review.get("author_association") or "").upper() in TRUSTED_ASSOCIATIONS


def _review_login(review: dict[str, Any], index: int = 0) -> str:
    login = str((review.get("user") or {}).get("login") or "")
    if login:
        return login
    # A deleted account yields user: null. Keep each such review as its own
    # identity so a blocking review is never silently dropped.
    review_id = review.get("id")
    return f"<anonymous:{review_id if review_id is not None else f'index-{index}'}>"


def _latest_by_login(reviews: list[dict[str, Any]]) -> list[dict[str, Any]]:
    by_login: dict[str, dict[str, Any]] = {}
    for index, review in enumerate(reviews):
        login = _review_login(review, index)
        current = by_login.get(login)
        if current is None or _order(review) >= _order(current):
            by_login[login] = review
    return list(by_login.values())


def _latest_decisive(reviews: list[dict[str, Any]]) -> list[dict[str, Any]]:
    decisive = [r for r in reviews if str(r.get("state") or "") in DECISIVE_STATES]
    return _latest_by_login(decisive)


def _state(review: dict[str, Any]) -> str:
    return str(review.get("state") or "")


def _at_head(review: dict[str, Any], head: str) -> bool:
    return str(review.get("commit_id") or "") == head


def _body(review: dict[str, Any]) -> str:
    return str(review.get("body") or "")


def _neutral_marker_body(body: str) -> bool:
    """Whether a body is a mis-formatted marker that says nothing else (#14728).

    A mis-formatted marker is inert only when the body says nothing else. Any other
    prose after it keeps main's reading, so a retraction ("REVIEW_READY <sha>" then
    "The evidence is weak.") still supersedes and vetoes instead of falling through
    to the description carrier.
    """
    parts = split_body(body)
    if parts is None:
        return False
    visible, fenced = parts
    if any(line.strip() for line in fenced):
        return False
    substantive = [line.strip() for line in visible if line.strip()]
    if not substantive or not marker_line_neutral(substantive[0]):
        return False
    remainder = substantive[1:]
    if not remainder:
        return True
    return len(remainder) == 1 and (
        remainder[0].lower() in CHATTER_BODIES
        or EXACT_HEAD_REVIEW.fullmatch(remainder[0]) is not None
    )


def _effective_statements(
    reviews: list[dict[str, Any]], head: str
) -> list[dict[str, Any]]:
    """Trusted current-head COMMENT bodies that speak for their login.

    #14728: a body supersedes the login's earlier statement unless it is inert.
    Recognised chatter, an empty body and a mis-formatted marker that
    ``marker_line_neutral`` scores neutral add nothing, so they must not remove a
    marker either. Any other body still supersedes, fail-closed.
    """
    return [
        r for r in reviews
        if _at_head(r, head)
        and _trusted(r)
        and _state(r) == "COMMENTED"
        and not comment_body_chatter(_body(r))
        and not _neutral_marker_body(_body(r))
    ]


def _withdrawn_by_later_native(
    statement: dict[str, Any], reviews: list[dict[str, Any]]
) -> bool:
    """#14728 review: a later native withdrawal (CHANGES_REQUESTED or DISMISSED)
    from the same login supersedes its earlier statement; a dismissed approval must
    not silently restore the statement it replaced."""
    login = _review_login(statement)
    return any(
        _review_login(review) == login
        and _state(review) in SUPERSEDING_STATES
        and _order(review) > _order(statement)
        for review in reviews
    )


def _comment_attests(review: dict[str, Any], head: str) -> bool:
    """Whether a COMMENT review's body is a positive carrier for ``head``."""
    body = _body(review)
    return comment_body_ready(body) or comment_body_verdict_ready(body, head)


def _cleared_by_later_positive(
    negative: dict[str, Any], reviews: list[dict[str, Any]], head: str
) -> bool:
    """A login vetoes if it has a negative statement at the head that no later
    positive statement from that same login clears. A blocker never clears a
    negative; a blocker alone, with no prior negative, does not veto."""
    login = _review_login(negative)
    return any(
        _review_login(review) == login
        and _order(review) > _order(negative)
        and not _withdrawn_by_later_native(review, reviews)
        and (
            (
                # #14728 finding: a clearing COMMENT must satisfy the same head
                # and trust guard as a clearing APPROVED review. A body posted at
                # an earlier head, or by an untrusted association, cannot
                # withdraw a statement made at the admitted head.
                _state(review) == "COMMENTED"
                and _at_head(review, head)
                and _trusted(review)
                and _comment_attests(review, head)
            )
            or (
                _state(review) == "APPROVED"
                and _at_head(review, head)
                and _trusted(review)
            )
        )
        for review in reviews
    )


def _negative_statements(
    reviews: list[dict[str, Any]], head: str
) -> list[dict[str, Any]]:
    """Trusted current-head COMMENT reviews that state a negative."""
    return [
        r for r in reviews
        if _at_head(r, head)
        and _trusted(r)
        and _state(r) == "COMMENTED"
        and (
            comment_body_verdict_negative(_body(r))
            or (
                comment_body_negative(_body(r))
                # A verdict-carrier body already screens its own later lines for
                # disposition statements and blockers, so the marker screening
                # must not veto it for also naming a positive marker later in the
                # same body.
                and not comment_body_verdict_ready(_body(r), head)
            )
        )
    ]


def reviews_allow_source_attestation(
    reviews: list[dict[str, Any]],
    *,
    head: str,
    author: str | None = None,
    pull: dict[str, Any] | None = None,
    selected: list[dict[str, Any]] | None = None,
) -> bool:
    """Whether review evidence admits qualification for ``head``.

    For diagnostics, append the review that actually admitted the head. A
    description has no review ID. No candidate is reported before the vetoes.
    """
    del author  # same-account COMMENT attestation is allowed; trust comes from author_association.
    if any(_state(r) != "PENDING" and not r.get("submitted_at") for r in reviews):
        return False  # cannot be ordered, so it cannot be proven superseded
    native = _latest_decisive(reviews)
    if any(_state(r) == "CHANGES_REQUESTED" for r in native):
        return False
    approvals = [
        r for r in native
        if _at_head(r, head) and _state(r) == "APPROVED" and _trusted(r)
    ]
    negatives = _negative_statements(reviews, head)
    if any(not _cleared_by_later_positive(r, reviews, head) for r in negatives):
        return False
    witness = approvals[0] if approvals else next(
        (
            r for r in _latest_by_login(_effective_statements(reviews, head))
            if not _withdrawn_by_later_native(r, reviews) and _comment_attests(r, head)
        ),
        None,
    )
    if witness is None:
        return pull_allows_source_attestation(pull, head=head)
    if selected is not None:
        selected.append(witness)
    return True


# Main-merge carry (#18997): a review marker attests the PR's own change. When the
# owner merges the base branch into an attested head H1 to refresh GitHub's merge
# preview, the new head H2 changes nothing the reviewer judged, yet the marker binds
# to H1. The carry admits H2 on H1's attestation only when every fact below holds;
# anything unread, unexpected or truncated refuses. Composition with the base is
# not attested here: the merge group still judges it on its own base_sha.
CARRY_MAX_HOPS = 5
# The compare API lists at most 300 files and omits the patch of a large file.
COMPARE_FILE_LIMIT = 300
SHA40 = re.compile(r"^[0-9a-f]{40}$")


class CommitFacts:
    """Commit parents and compare results, read offline from a facts file.

    File shape: ``{"base": <ref or sha>, "parents": {sha: [sha, ...]},
    "compare": {"<a>...<b>": <GitHub compare object>},
    "entries": {commit: {path: [mode, blob sha]}}}``. A missing parents, compare
    or commit entry raises, so the carry refuses; a path absent under a listed
    commit is a file absent at that commit.
    """

    def __init__(self, data: dict[str, Any]) -> None:
        base = data.get("base")
        if not isinstance(base, str) or not base:
            raise ValueError("commit facts need a base")
        self.base = base
        self._parents = data.get("parents") or {}
        self._compare = data.get("compare") or {}
        self._entries = data.get("entries") or {}
        if not all(isinstance(m, dict) for m in (self._parents, self._compare, self._entries)):
            raise ValueError("commit facts parents/compare/entries must be objects")

    def parents(self, sha: str) -> list[str]:
        parents = self._parents[sha]
        if not isinstance(parents, list) or not all(isinstance(p, str) for p in parents):
            raise ValueError(f"parents of {sha} are not a list of SHAs")
        return parents

    def compare(self, base: str, head: str) -> dict[str, Any]:
        result = self._compare[f"{base}...{head}"]
        if not isinstance(result, dict):
            raise ValueError(f"compare {base}...{head} is not an object")
        return result

    def entry(self, commit: str, path: str) -> tuple[str, str] | None:
        """``(mode, blob sha)`` of ``path`` at ``commit``, or None when absent."""
        found = self._entries[commit].get(path)
        if found is None:
            return None
        if not isinstance(found, list) or len(found) != 2 or not all(isinstance(v, str) for v in found):
            raise ValueError(f"entry {path} at {commit} is not [mode, sha]")
        return found[0], found[1]


class LiveCommitFacts(CommitFacts):
    """The same facts read with ``gh api``; the base is the live base branch tip."""

    def __init__(self, repository: str, base_ref: str) -> None:
        super().__init__({"base": base_ref})
        self.repository = repository
        self._trees: dict[str, dict[str, tuple[str, str, str]]] = {}

    def _get(self, path: str) -> Any:
        out = subprocess.run(
            ["gh", "api", f"repos/{self.repository}/{path}"],
            check=True,
            capture_output=True,
            text=True,
            encoding="utf-8",
            timeout=120,
        ).stdout
        return json.loads(out)

    def parents(self, sha: str) -> list[str]:
        commit = self._get(f"commits/{sha}")
        parents = commit.get("parents") if isinstance(commit, dict) else None
        if not isinstance(parents, list):
            raise ValueError(f"commit {sha} has no parent list")
        return [str((p or {}).get("sha") or "") for p in parents]

    def compare(self, base: str, head: str) -> dict[str, Any]:
        result = self._get(f"compare/{base}...{head}")
        if not isinstance(result, dict):
            raise ValueError(f"compare {base}...{head} is not an object")
        return result

    def _tree(self, sha: str) -> dict[str, tuple[str, str, str]]:
        """One tree level as name -> (mode, type, sha); cached, since unchanged
        directories share a tree sha across the commits a hop reads."""
        if sha not in self._trees:
            tree = self._get(f"git/trees/{sha}")
            if not isinstance(tree, dict) or tree.get("truncated") or not isinstance(tree.get("tree"), list):
                raise ValueError(f"tree {sha} is truncated or unreadable")
            self._trees[sha] = {
                str(e.get("path")): (str(e.get("mode")), str(e.get("type")), str(e.get("sha")))
                for e in tree["tree"]
                if isinstance(e, dict)
            }
        return self._trees[sha]

    def entry(self, commit: str, path: str) -> tuple[str, str] | None:
        # The trees API resolves a commit sha to its root tree.
        current = commit
        *dirs, name = path.split("/")
        for part in dirs:
            found = self._tree(current).get(part)
            if found is None or found[1] != "tree":
                return None
            current = found[2]
        found = self._tree(current).get(name)
        if found is None or found[1] == "tree":
            return None
        return found[0], found[2]


def _patch_counts(patch: str) -> tuple[int, int]:
    additions = deletions = 0
    for line in patch.split("\n"):
        if line.startswith("+"):
            additions += 1
        elif line.startswith("-"):
            deletions += 1
    return additions, deletions


def normalized_change(compare: dict[str, Any]) -> dict[str, tuple[str, str, tuple[str, ...]]] | None:
    """Per-file change of a compare result with hunk line numbers dropped.

    Context lines stay, so a base edit next to a PR hunk changes the result. None
    means the diff cannot be read in full: too many files, a file without a patch
    (binary, mode-only or too large) or a patch whose +/- lines disagree with the
    file's counts (truncated).
    """
    files = compare.get("files")
    if not isinstance(files, list) or len(files) >= COMPARE_FILE_LIMIT:
        return None
    change: dict[str, tuple[str, str, tuple[str, ...]]] = {}
    for entry in files:
        if not isinstance(entry, dict):
            return None
        name = entry.get("filename")
        patch = entry.get("patch")
        if not isinstance(name, str) or not name or name in change:
            return None
        if not isinstance(patch, str) or not patch:
            return None
        if _patch_counts(patch) != (entry.get("additions"), entry.get("deletions")):
            return None
        lines = tuple("@@" if line.startswith("@@") else line for line in patch.split("\n"))
        change[name] = (
            str(entry.get("status") or ""),
            str(entry.get("previous_filename") or ""),
            lines,
        )
    return change


HUNK_HEADER = re.compile(r"^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@")


def hunk_ranges(patch: str) -> list[tuple[int, int, int, int]] | None:
    """``(old_start, old_len, new_start, new_len)`` per hunk, or None if unparsable."""
    ranges = []
    for line in patch.split("\n"):
        if not line.startswith("@@"):
            continue
        match = HUNK_HEADER.match(line)
        if match is None:
            return None
        old_start, old_len, new_start, new_len = match.groups()
        ranges.append((
            int(old_start), 1 if old_len is None else int(old_len),
            int(new_start), 1 if new_len is None else int(new_len),
        ))
    return ranges


def map_line(line: int, main_hunks: list[tuple[int, int, int, int]]) -> int | None:
    """Where an unchanged line of the merge base sits after the base's own change,
    or None when the line falls inside one of the base's hunks (context included)."""
    shift = 0
    for old_start, old_len, _, new_len in main_hunks:
        if old_len == 0:
            if line > old_start:
                shift += new_len
            continue
        if line < old_start:
            continue
        if line < old_start + old_len:
            return None
        shift += new_len - old_len
    return line + shift


def _hunks_follow_base(before_patch: str, after_patch: str, main_patch: str) -> bool:
    """Whether each PR hunk at H2 sits exactly where the base's change moved the
    lines the same hunk covered at H1, so an identical hunk elsewhere refuses."""
    before, after, main = hunk_ranges(before_patch), hunk_ranges(after_patch), hunk_ranges(main_patch)
    if before is None or after is None or main is None or len(before) != len(after):
        return False
    for (b_old, b_len, b_new, _), (a_old, a_len, a_new, _) in zip(before, after):
        if b_len != a_len or a_new - a_old != b_new - b_old:
            return False
        last = b_old + max(b_len, 1) - 1
        start, end = map_line(b_old, main), map_line(last, main)
        if start is None or end is None or start != a_old or end - start != last - b_old:
            return False
    return True


def _files_follow_base(
    facts: CommitFacts, *, base: str, merged: str, earlier: str, head: str,
    before: dict[str, Any], after: dict[str, Any],
) -> str:
    """Tree-level checks the compare diff cannot see: file modes, and where each
    PR file sits. Returns the refusal reason, or "" when every file holds.

    A file the base did not touch must be identical (blob and mode) at both
    heads. A file the base did touch keeps its mode on both sides and each PR
    hunk must follow the base's line shift.
    """
    main_patches: dict[str, Any] | None = None
    for entry in before.get("files") or []:
        name = str(entry.get("filename"))
        old = str(entry.get("previous_filename") or name)
        at_base, at_merged = facts.entry(base, old), facts.entry(merged, old)
        at_earlier, at_head = facts.entry(earlier, name), facts.entry(head, name)
        if (at_earlier or ("",))[0] != (at_head or ("",))[0]:
            return f"{name} has a different file mode at {head} than at {earlier}"
        if at_base == at_merged:
            if at_earlier != at_head:
                return f"{name} differs at {head} from {earlier} although the base did not touch it"
            continue
        if (at_base or ("",))[0] != (at_merged or ("",))[0]:
            return f"the base changed the file mode of {old}"
        if main_patches is None:
            main = facts.compare(base, merged)
            files = main.get("files")
            if not isinstance(files, list) or len(files) >= COMPARE_FILE_LIMIT:
                return "the base's own diff is truncated"
            main_patches = {str(f.get("filename")): f for f in files if isinstance(f, dict)}
        main_file = main_patches.get(old)
        main_patch = (main_file or {}).get("patch")
        if (
            not isinstance(main_patch, str)
            or str((main_file or {}).get("status")) != "modified"
            or _patch_counts(main_patch) != (main_file.get("additions"), main_file.get("deletions"))
        ):
            return f"the base's change to {old} cannot be read in full"
        after_patch = next(
            (str(f.get("patch")) for f in after.get("files") or [] if f.get("filename") == name),
            "",
        )
        if not _hunks_follow_base(str(entry.get("patch")), after_patch, main_patch):
            return f"a hunk in {name} at {head} is not where the base's change moved it"
    return ""


def _head_has_statement(reviews: list[dict[str, Any]], head: str) -> bool:
    """Whether anyone trusted said anything substantive at ``head`` itself."""
    return bool(_effective_statements(reviews, head) or _negative_statements(reviews, head))


def carry_step(facts: CommitFacts, head: str) -> tuple[str | None, str]:
    """The earlier head whose change ``head`` repeats, or None and why not."""
    parents = facts.parents(head)
    if len(parents) != 2 or not all(SHA40.match(p) for p in parents):
        return None, f"{head} is not a two-parent merge commit"
    earlier, merged = parents
    on_base = facts.compare(merged, facts.base)
    if on_base.get("status") not in ("ahead", "identical"):
        return None, f"second parent {merged} is not an ancestor of the live base {facts.base}"
    after = facts.compare(merged, head)
    if str((after.get("merge_base_commit") or {}).get("sha") or "") != merged:
        return None, f"compare {merged}...{head} does not start at the merged parent"
    before = facts.compare(merged, earlier)
    after_change = normalized_change(after)
    before_change = normalized_change(before)
    if after_change is None or before_change is None:
        return None, "a compare diff is truncated or has a file without a readable patch"
    if after_change != before_change:
        differing = sorted(
            name
            for name in set(after_change) | set(before_change)
            if after_change.get(name) != before_change.get(name)
        )
        return None, (
            f"the change at {head} differs from the change at {earlier} in "
            f"{', '.join(differing[:5])}"
        )
    base = str((before.get("merge_base_commit") or {}).get("sha") or "")
    if not SHA40.match(base):
        return None, f"compare {merged}...{earlier} names no merge base"
    why = _files_follow_base(
        facts, base=base, merged=merged, earlier=earlier, head=head, before=before, after=after
    )
    if why:
        return None, why
    return earlier, ""


def carried_attestation(
    reviews: list[dict[str, Any]], *, head: str, facts: CommitFacts,
    selected: list[dict[str, Any]] | None = None,
) -> tuple[str | None, list[str]]:
    """The attested head that ``head`` carries from across base merges, if any.

    Each hop requires: ``head`` has two parents, the first an earlier head and the
    second an ancestor of the live base; no trusted statement at ``head``; and the
    per-file diff from the second parent to ``head`` equals the earlier head's
    diff from its merge base with that parent. The earlier head must hold an
    effective attestation under the ordinary rules, supersession included, or
    carry one itself, for at most ``CARRY_MAX_HOPS`` hops.
    """
    notes: list[str] = []
    current = head
    for _ in range(CARRY_MAX_HOPS):
        if _head_has_statement(reviews, current):
            notes.append(f"{current} has its own trusted review statement, which does not admit it")
            return None, notes
        try:
            earlier, why = carry_step(facts, current)
        except (KeyError, OSError, subprocess.SubprocessError, ValueError, TypeError) as exc:
            notes.append(f"commit facts for {current} could not be read ({type(exc).__name__})")
            return None, notes
        if earlier is None:
            notes.append(why)
            return None, notes
        if reviews_allow_source_attestation(reviews, head=earlier, selected=selected):
            return earlier, notes
        current = earlier
    notes.append(f"no attested head within {CARRY_MAX_HOPS} base merges")
    return None, notes


# #14929: a refusal used to print one generic line, so a carrier that a later
# line of its own body refused (or a later same-login body that superseded an
# attesting review at an unchanged head) read exactly like "no review at this
# head". These helpers only explain a refusal that
# ``reviews_allow_source_attestation`` already reached; they never decide one.
DETAIL_SNIPPET_LIMIT = 160
VERDICT_SHORT_SHA_LINE = re.compile(
    r"^VERDICT:[ \t]+APPROVE[ \t]+(?P<sha>[0-9a-f]{7,39})(?![0-9a-f])", re.IGNORECASE
)
VERDICT_OPEN = re.compile(r"^VERDICT:", re.IGNORECASE)
VERDICT_LONG_SHA_LINE = re.compile(
    r"^VERDICT:[ \t]+APPROVE[ \t]+[0-9a-f]{40}[0-9a-z_]", re.IGNORECASE
)


def _log_safe(text: str) -> str:
    """One log line: control characters folded, workflow-command colons split and
    ``%`` escaped, so untrusted review data cannot start or alter a command."""
    flat = re.sub(r"[\x00-\x1f\x7f\u0085\u2028\u2029]+", " ", str(text)).strip()
    while "::" in flat:
        flat = flat.replace("::", ": :")
    return flat.replace("%", "%25")


def _snippet(text: str) -> str:
    """A short quotation of review text for a detail line."""
    flat = re.sub(r"[\x00-\x1f\x7f\u0085\u2028\u2029]+", " ", text).strip()
    if len(flat) > DETAIL_SNIPPET_LIMIT:
        return flat[: DETAIL_SNIPPET_LIMIT - 3] + "..."
    return flat


def _refusing_later_line(lines: list[str], *, verdict_carrier: bool) -> str | None:
    """The first later line that makes the carrier refuse, with the same tests
    ``comment_body_ready`` (marker) or ``comment_body_verdict_ready`` (verdict) apply."""
    for line in lines[1:]:
        if verdict_carrier:
            if not positive_line(line) and (STATE_LINE.match(line) or negation_hit(line)):
                return line
            continue
        verdict = verdict_disposition(line)
        if verdict is not None:
            if not verdict:
                return line
        elif not positive_line(line) and (STATE_LINE.match(line) or negation_hit(line)):
            return line
    return None


def body_refusal_reason(body: str, head: str) -> str | None:
    """Why a COMMENT body attests nothing for ``head``; ``None`` when it attests."""
    if comment_body_ready(body) or comment_body_verdict_ready(body, head):
        return None
    parts = split_body(body)
    if parts is None:
        return "the body has an unclosed code fence or HTML comment, so it is ambiguous"
    visible, fenced = parts
    substantive = [line for line in visible if line.strip()]
    if not substantive:
        return "the body is empty"
    first = substantive[0]
    if VERDICT_OPEN.match(first):
        verdict = _verdict_first_line(body)
        if verdict is None:
            long_sha = VERDICT_LONG_SHA_LINE.match(first)
            if long_sha is not None:
                return (
                    "its VERDICT SHA runs into more hex digits or prose; the carrier "
                    f"needs the full 40-hex head {head} followed by a space or nothing"
                )
            short = VERDICT_SHORT_SHA_LINE.match(first)
            if short is not None:
                return (
                    f"its VERDICT line names the short SHA {short.group('sha')}; "
                    f"the carrier needs the full 40-hex head {head}"
                )
            if VERDICT_APPROVE_LINE.match(first) is not None:
                return (
                    "the text after the SHA on its VERDICT line conditions or "
                    f"contradicts the approval: '{_snippet(first)}'"
                )
            return f"its first line is not `VERDICT: APPROVE {head}`: '{_snippet(first)}'"
        if verdict[0] == "block":
            return f"its first line is a VERDICT: BLOCK statement: '{_snippet(first)}'"
        if verdict[1] != head:
            if verdict[1].lower() == head:
                return f"its VERDICT SHA is uppercase; write the head as {head}"
            return f"its VERDICT line names {verdict[1]}, not the head {head}"
        # Same line lists as comment_body_verdict_ready: header rows dropped.
        lines = [
            line for line in without_verdict_table_headers(visible) if line.strip()
        ]
        verdict_carrier = True
    elif MARKER_OPEN.match(normalize_body(first)):
        if not positive_line(first):
            return (
                "its marker line carries a tail outside the closed vocabulary "
                f"(post the bare marker or `SOURCE_REVIEW_READY for head {head}`): "
                f"'{_snippet(first)}'"
            )
        lines = [
            line for line in without_verdict_table_headers(visible) if line.strip()
        ]
        verdict_carrier = False
    else:
        return (
            "its first line is neither a readiness marker nor "
            f"`VERDICT: APPROVE {head}`: '{_snippet(first)}'"
        )
    fenced_lines = without_verdict_table_headers(fenced)
    for line in fenced_lines:
        if (
            STATE_TOKEN.search(line)
            or BARE_STATE_TOKEN.search(line)
            or negation_hit(line)
        ):
            return (
                "a line inside a code fence states a disposition or a blocker or "
                f"retraction phrase: '{_snippet(line)}'"
            )
    refusing = _refusing_later_line(lines, verdict_carrier=verdict_carrier)
    if refusing is not None:
        phrase = _phrase(refusing)
        what = f"matches a blocker or retraction phrase{phrase}" if phrase else "states a disposition"
        return (
            f"a later line of its own body {what}, which refuses the carrier even "
            f"as narration; reword or drop it: '{_snippet(refusing)}'"
        )
    return "it does not carry a positive disposition for this head"


def _phrase(line: str) -> str:
    """The blocker or retraction phrase ``line`` matches, quoted, or empty."""
    match = NEGATION.search(
        strip_negated_verdict_word(strip_negated_blocker(strip_negated_change(line)))
    )
    if match is None or not match.group(0).strip():
        return ""
    return f" (phrase '{_snippet(match.group(0))}')"


def negative_reason(body: str, head: str) -> str:
    """Why a body reads as a negative statement (the veto), not merely why it
    does not attest. Mirrors ``comment_body_verdict_negative`` and
    ``comment_body_negative``."""
    if comment_body_verdict_negative(body):
        parts = split_body(body)
        first = next((line for line in parts[0] if line.strip()), "") if parts else ""
        return f"its first line is a VERDICT: BLOCK statement: '{_snippet(first)}'"
    parts = split_body(body)
    if parts is None:
        return "the body has an unclosed code fence or HTML comment, so it is ambiguous"
    visible, fenced = parts
    visible = without_verdict_table_headers(visible)
    fenced = without_verdict_table_headers(fenced)
    substantive = [line for line in visible if line.strip()]
    if substantive and (
        positive_line(substantive[0]) or _verdict_first_line(body) == ("approve", head)
    ):
        # A well-formed carrier line reads negative only because the rest of the
        # body refused it, so that refusal is the reason.
        return body_refusal_reason(body, head) or "it states a negative"
    neutral_first = bool(substantive) and marker_line_neutral(substantive[0])
    for index, line in enumerate(substantive):
        if neutral_first and index == 0:
            continue
        if verdict_disposition(line) is False or STATE_LINE.match(line):
            return f"a line states a disposition: '{_snippet(line)}'"
        if STATE_MENTION.search(line) and negation_hit(line):
            return (
                f"a line names a review state and retracts or blocks it{_phrase(line)}: "
                f"'{_snippet(line)}'"
            )
    if neutral_first and len(substantive) > 1:
        return (
            "a mis-formatted marker line is followed by other prose, so the body keeps "
            f"its negative reading: '{_snippet(substantive[1])}'"
        )
    for line in substantive:
        if negation_hit(line):
            return (
                f"a line matches a blocker or retraction phrase{_phrase(line)}: "
                f"'{_snippet(line)}'"
            )
    for line in fenced:
        if (
            STATE_TOKEN.search(line)
            or BARE_STATE_TOKEN.search(line)
            or negation_hit(line)
        ):
            return (
                "a line inside a code fence states a disposition or a blocker or "
                f"retraction phrase: '{_snippet(line)}'"
            )
    return body_refusal_reason(body, head) or "it states a negative"


def _review_id(review: dict[str, Any]) -> str:
    """Only print a native decimal ID. Older fixtures can omit it."""
    value = review.get("id")
    if isinstance(value, (int, str)) and re.fullmatch(r"[1-9][0-9]{0,19}", str(value)):
        return str(value)
    return "unavailable"


def _attestation_source(selected: list[dict[str, Any]]) -> str:
    if not selected:
        return "PR description"
    review = selected[0]
    return f"{_state(review)} review ID {_review_id(review)}"


def _superseded_note(
    statement: dict[str, Any], reviews: list[dict[str, Any]], head: str
) -> str:
    """Name the same login's earlier attesting review at ``head`` that
    ``statement`` replaced, the silent revocation #14929 reports."""
    login = _review_login(statement)
    earlier = [
        r for r in _effective_statements(reviews, head)
        if r is not statement
        and _review_login(r) == login
        and _order(r) < _order(statement)
        and _comment_attests(r, head)
    ]
    if not earlier:
        return ""
    previous = max(earlier, key=_order)
    return (
        ". It supersedes the same login's attesting review at "
        f"{previous.get('submitted_at')} (review ID {_review_id(previous)}) although the head has not "
        "changed; post a fresh plain marker review"
    )


def _describe(review: dict[str, Any]) -> str:
    # A deleted user's internal identity contains the raw ID. Display it only
    # through _review_id, without changing how the reader groups reviews.
    login = (review.get("user") or {}).get("login") or "<anonymous>"
    return (
        f"{login}'s review at {review.get('submitted_at')} "
        f"(review ID {_review_id(review)})"
    )


def refusal_details(
    reviews: list[dict[str, Any]],
    *,
    head: str,
    pull: dict[str, Any] | None = None,
) -> list[str]:
    """Name what refused a head's attestation, for the log (#14929).

    Diagnostic only: it reports the evidence ``reviews_allow_source_attestation``
    reads and never changes its answer.
    """
    if reviews_allow_source_attestation(reviews, head=head, pull=pull):
        return []
    details: list[str] = []
    unordered = [r for r in reviews if _state(r) != "PENDING" and not r.get("submitted_at")]
    if unordered:
        details.append(
            f"{len(unordered)} submitted review(s) have no timestamp, so supersession "
            "cannot be ordered"
        )
    for native in _latest_decisive(reviews):
        if _state(native) == "CHANGES_REQUESTED":
            details.append(
                f"{_describe(native)} is a native CHANGES_REQUESTED; only a later "
                "APPROVED or DISMISSED review from that login clears it"
            )
    reported: set[int] = set()
    for negative in _negative_statements(reviews, head):
        if _cleared_by_later_positive(negative, reviews, head):
            continue
        reported.add(id(negative))
        reason = negative_reason(_body(negative), head)
        detail = (
            f"{_describe(negative)} on this head vetoes admission: {reason}. A later "
            f"SOURCE_REVIEW_READY, `VERDICT: APPROVE {head}` or native APPROVED review "
            "from the same login on this head clears it"
        )
        details.append(detail + _superseded_note(negative, reviews, head))
    effective = _effective_statements(reviews, head)
    for latest in _latest_by_login(effective):
        if _withdrawn_by_later_native(latest, reviews):
            details.append(
                f"{_describe(latest)} was withdrawn by a later native review from "
                "the same login"
            )
            continue
        if _comment_attests(latest, head) or id(latest) in reported:
            continue
        reason = body_refusal_reason(_body(latest), head) or "it attests nothing"
        detail = f"{_describe(latest)} is that login's latest on this head and attests nothing: {reason}"
        details.append(detail + _superseded_note(latest, reviews, head))
    if not effective and not any(
        _at_head(r, head) and _state(r) == "APPROVED" and _trusted(r) for r in reviews
    ):
        others = sum(1 for r in reviews if _trusted(r) and not _at_head(r, head))
        untrusted = sum(1 for r in reviews if _at_head(r, head) and not _trusted(r))
        inert = sum(
            1 for r in reviews
            if _at_head(r, head) and _trusted(r) and _state(r) == "COMMENTED"
        )
        other_states = sorted({
            _state(r) for r in reviews
            if _at_head(r, head) and _trusted(r) and _state(r) not in ("COMMENTED", "APPROVED")
        })
        detail = f"no trusted review on head {head} carries an attestation"
        if inert:
            detail += (
                f"; {inert} trusted COMMENT review(s) on this head are empty, recognised "
                "chatter or a marker with only a commit after it, which attest nothing"
            )
        if other_states:
            detail += f"; trusted reviews on this head in state {', '.join(other_states)} attest nothing"
        if others:
            detail += f"; {others} trusted review(s) target other commits"
        if untrusted:
            detail += f"; {untrusted} review(s) on this head come from untrusted associations"
        details.append(detail)
    if not details and not pull_allows_source_attestation(pull, head=head):
        details.append(
            f"the description carries no `Source review: REVIEW_READY {head}` line "
            "for this head"
        )
    return details


def parse_paginated(text: str) -> list[dict[str, Any]]:
    """Concatenate the JSON arrays ``gh api --paginate`` prints, one per page."""
    decoder = json.JSONDecoder()
    reviews: list[dict[str, Any]] = []
    index = 0
    while index < len(text):
        if text[index].isspace():
            index += 1
            continue
        page, index = decoder.raw_decode(text, index)
        if not isinstance(page, list) or not all(isinstance(item, dict) for item in page):
            raise ValueError("review page is not a list of review objects")
        reviews.extend(page)
    return reviews


def fetch_reviews(repository: str, pr_number: str) -> list[dict[str, Any]]:
    """Read every native review page; any failure raises so callers fail closed."""
    out = subprocess.run(
        [
            "gh",
            "api",
            "--paginate",
            f"repos/{repository}/pulls/{pr_number}/reviews?per_page=100",
        ],
        check=True,
        capture_output=True,
        text=True,
        encoding="utf-8",
        timeout=120,
    ).stdout
    return parse_paginated(out)


def fetch_pull(repository: str, pr_number: str) -> dict[str, Any]:
    """Read the pull request object; any failure raises."""
    out = subprocess.run(
        ["gh", "api", f"repos/{repository}/pulls/{pr_number}"],
        check=True,
        capture_output=True,
        text=True,
        encoding="utf-8",
        timeout=120,
    ).stdout
    pull = json.loads(out)
    if not isinstance(pull, dict):
        raise ValueError("pull request response is not an object")
    return pull


def self_test() -> None:
    assert [r["n"] for r in parse_paginated('[{"n":1}]\n[{"n":2},{"n":3}]\n[]')] == [1, 2, 3]

    cases: list[tuple[str, bool]] = [
        ("SOURCE_REVIEW_READY", True),
        ("REVIEW_READY", True),
        ("REVIEW_INCOMPLETE", False),
        (
            "REVIEW_INCOMPLETE. This candidate is not SOURCE_REVIEW_READY; behavioral proof is missing.",
            False,
        ),
        ("REVIEW_INCOMPLETE. Example:\n```\nREVIEW_READY\n```", False),
        (
            "Previous result was REVIEW_READY; current disposition: REPAIR_REQUIRED.",
            False,
        ),
        ("No longer SOURCE_REVIEW_READY. REPAIR_REQUIRED.", False),
        ("disposition: SOURCE_REVIEW_READY", True),
        ("disposition: REVIEW_READY\ndisposition: REPAIR_REQUIRED", False),
        ("`SOURCE_REVIEW_READY`", False),
        ("> SOURCE_REVIEW_READY", False),
        ("REVIEW_READY\n\nChecked the diff and the oracle.", True),
        ("REVIEW_READY was withdrawn", False),
        ("REVIEW_READY: no", False),
        ("SOURCE_REVIEW_READY, but repairs required", False),
        ("REVIEW_READY\nREPAIR_REQUIRED", False),
        ("REVIEW_READY\nREVIEW_INCOMPLETE", False),
        ("REVIEW_READY\n  disposition: REPAIR_REQUIRED", False),
        ("REVIEW_READY\n- disposition: REPAIR_REQUIRED", False),
        ("REVIEW_READY\n> disposition: REPAIR_REQUIRED", False),
        ("REVIEW_READY\n**disposition: REPAIR_REQUIRED**", False),
        ("REVIEW_READY\n```\ndisposition: REPAIR_REQUIRED", False),
        ("<!--\ndisposition: REVIEW_READY\n-->", False),
        ("<!-- unclosed\nREVIEW_READY", False),
        ("REVIEW_READY\n<!-- note -->\ndisposition: REVIEW_READY", True),
        ("", False),
        ("REVIEW_READY\nnot ready; repairs are required", False),
        ("REVIEW_READY\nThis is no longer ready", False),
        ("REVIEW_READY\nRepairs are required before merge", False),
        # #14355: a negated change/repair phrase is resolved work, not a blocker.
        # "Resolved with no code change needed." admits only because the strip ran.
        ("REVIEW_READY\nResolved with no code change needed.", True),
        ("REVIEW_READY\nThree Devin threads resolved, no code changes needed.", True),
        ("REVIEW_READY\nResolved without a code change.", True),
        # #14355: a comma resets the clause, so a benign cue earlier in the
        # sentence does not suppress the strip.
        (
            "REVIEW_READY\nThe Devin thread was a false positive, no code change needed.",
            True,
        ),
        (
            "REVIEW_READY\nThe finding is not applicable, no changes needed.",
            True,
        ),
        ("REVIEW_READY\nGemini isn't available, no changes needed.", True),
        # #14355: a hyphenated build/ci idiom is not a blocker.
        (
            "REVIEW_READY\nHosted CI fail-closed on this change; no code change needed.",
            True,
        ),
        (
            "REVIEW_READY\nBuild fail-fast behaviour verified; no changes needed.",
            True,
        ),
        ("REVIEW_READY\nCode change needed.", False),
        ("REVIEW_READY\nA change is needed.", False),
        ("REVIEW_READY\nChanges required.", False),
        # #16193: a subject word from the widened closed set is still filler.
        (
            "REVIEW_READY\nThe key is the same, so no cache version change is needed.",
            True,
        ),
        ("REVIEW_READY\nNo test changes needed.", True),
        ("REVIEW_READY\nNo schema change is required.", True),
        ("REVIEW_READY\nCache version change is needed.", False),
        ("REVIEW_READY\nNo cache version change needed. The build is red.", False),
        ("REVIEW_READY\nNo findings and schema change needed.", False),
        (
            "SOURCE_REVIEW_READY\nNo cache version change is needed. REPAIR_REQUIRED.",
            False,
        ),
        ("REVIEW_READY\nRepairs required.", False),
        ("REVIEW_READY\nNo code change needed, but repairs required.", False),
        # #14355: the real #14117 line 6 is mid-line, followed by other sentences.
        (
            "REVIEW_READY\n- Review input: three Devin threads, each answered in the PR "
            "conversation and resolved with no code change needed. Gemini had no findings. "
            "CodeRabbit was rate limited and ub-review was cancelled, so neither supplied a "
            "review; the owning session's inline source review stands in for them.",
            True,
        ),
        ("REVIEW_READY\nNo code change needed. All threads resolved.", True),
        ("REVIEW_READY\nNo code change needed. Gemini had no findings.", True),
        ("REVIEW_READY\nNo changes are needed. The build is red.", False),
        ("REVIEW_READY\nNo code change needed. Tests fail.", False),
        ("REVIEW_READY\nNo code change needed. Repairs required.", False),
        ("REVIEW_READY\nNo changes are needed. The build fails.", False),
        ("REVIEW_READY\nNo changes are needed. The build is broken.", False),
        ("REVIEW_READY\nNo changes are needed. The build is failing.", False),
        ("REVIEW_READY\nNo code change needed. A fix is needed.", False),
        # #14355: a refutation after the phrase, in the same sentence, refuses.
        ("REVIEW_READY\nNo changes are needed. That is false.", False),
        ("REVIEW_READY\nNo changes are needed; that is false.", False),
        ("REVIEW_READY\nNo changes are needed. That is not true.", False),
        ("REVIEW_READY\nNo changes are needed. I deny it.", False),
        ("REVIEW_READY\nNo changes are needed. That is a lie.", False),
        ("REVIEW_READY\nNo changes are needed. Incorrect.", False),
        ("REVIEW_READY\nNo changes are needed. Wrong.", False),
        ("REVIEW_READY\nNo code change needed. Not so.", False),
        ("REVIEW_READY\nNo changes are needed. Not true.", False),
        ("REVIEW_READY\nNo changes are needed. That isn't true.", False),
        ("REVIEW_READY\nNo changes are needed. This isn't correct.", False),
        ("REVIEW_READY\nNo changes are needed. That claim is false.", False),
        ("REVIEW_READY\nNo changes are needed. The above is false.", False),
        ("REVIEW_READY\nNo changes are needed. That assertion is false.", False),
        ("REVIEW_READY\nNo changes are needed. This claim is false.", False),
        ("REVIEW_READY\nNo changes are needed. The statement is false.", False),
        ("REVIEW_READY\nNo changes are needed. The claim is false.", False),
        ("REVIEW_READY\nNo changes are needed. The assertion is false.", False),
        ("REVIEW_READY\nNo changes are needed. The finding is false.", False),
        ("REVIEW_READY\nNo changes are needed. The report is false.", False),
        ("REVIEW_READY\nNo changes are needed. This statement is untrue.", False),
        ("REVIEW_READY\nNo changes are needed. All green.", True),
        # #16222: a no-change statement cannot resolve a following live defect.
        ("SOURCE_REVIEW_READY\nNo code change needed. The suite is incomplete.", False),
        ("SOURCE_REVIEW_READY\nNo code change needed. The lane is stuck.", False),
        ("SOURCE_REVIEW_READY\nNo code change needed. The owner is unreadable.", False),
        ("SOURCE_REVIEW_READY\nNo code change needed. The build is down.", False),
        ("REVIEW_READY\nNo changes are needed. Nothing is wrong. The build is down.", False),
        ("REVIEW_READY\nThe repair is complete. No further changes needed.", True),
        # #14355: ordinary prose with a cue word is not a refutation.
        ("REVIEW_READY\nNo changes are needed. Nothing is wrong.", True),
        ("REVIEW_READY\nNo changes are needed. No incorrect claims.", True),
        (
            "REVIEW_READY\nNo code change needed. The wrong file was not touched.",
            True,
        ),
        (
            "REVIEW_READY\nNo changes are needed. All good, false alarm earlier.",
            True,
        ),
        # #14355: an unlisted refutation ahead of the phrase is not resolved work.
        ("REVIEW_READY\nIt's not accurate that no changes are needed.", False),
        ("REVIEW_READY\nIt's not correct that no changes are needed.", False),
        (
            "REVIEW_READY\nIt would be wrong to claim no changes are needed.",
            False,
        ),
        ("REVIEW_READY\nI disagree that no changes are needed.", False),
        ("REVIEW_READY\nI don't believe no changes are needed.", False),
        ("REVIEW_READY\nI doubt no changes are needed.", False),
        # Graphite thread examples.
        (
            "REVIEW_READY\nNo code change needed. The Devin thread was a false positive.",
            True,
        ),
        ("REVIEW_READY\nNo code change needed. Gemini isn't available.", True),
        # #14355: a refuted phrase is not resolved work.
        ("REVIEW_READY\nIt is not true that no changes are needed.", False),
        ("REVIEW_READY\nIt is false that no change is needed.", False),
        ("REVIEW_READY\nNo changes are needed is false.", False),
        ("REVIEW_READY\nNo code change needed is not correct.", False),
        ("REVIEW_READY\nNo changes are needed -- the build is red.", False),
        ("REVIEW_READY\nThere is no truth to the claim that no changes are needed.", False),
        ("REVIEW_READY\nIt is a lie that no changes are needed.", False),
        ("REVIEW_READY\nIt is wrong to say that no changes are needed.", False),
        ("REVIEW_READY\nNobody could say that no changes are needed.", False),
        ("REVIEW_READY\nno findings, code change needed", False),
        ("REVIEW_READY — head 7c50f64fa93c3e40533240fbe4fd0e9ac7398eab", True),
        ("REVIEW_READY \u2014 head 7c50f64fa\n\nAngles: correctness. Findings: nothing blocking; hosted CI not run; fail-closed on missing data.", True),
        ("REVIEW_READY - head 7c50f64\nNo findings.", True),
        ("REVIEW_READY \u2014 head xyz", False),
        ("REVIEW_READY for the current candidate.\n\ndisposition: REVIEW_READY, subject to final unchanged-head refresh.", True),
        ("REVIEW_READY \u2014 native qualification and integration review complete.\ndisposition: REVIEW_READY for the installed candidate.", True),
        ("REVIEW_READY \u2014 exact-head source, native-proof, current-findings and integration review complete.", True),
        ("REVIEW_READY \u2014 head b9a71b72\n**The blocker is fixed.** The case now adds `unsafe { x.unreachable_unchecked() }`.", True),
        ("REVIEW_READY \u2014 not ready", False),
        ("REVIEW_READY \u2014 REPAIR_REQUIRED", False),
        ("REVIEW_READY \u2014 pending fix", False),
        ("REVIEW_READY, blocked on CI", False),
        ("REVIEW_READY \u2014 blocking issue found", False),
        ("REVIEW_READY \u2014 do not merge", False),
        ("REVIEW_READY \u2014 changes requested", False),
        ("REVIEW_READY \u2014 failing tests remain", False),
        ("REVIEW_READY \u2014 stale", False),
        ("REVIEW_READY, if CI passes", False),
        ("REVIEW_READY \u2014 only after fix", False),
        ("REVIEW_READY \u2014 awaiting CI", False),
        ("REVIEW_READY\nDo not merge", False),
        ("REVIEW_READY\nI take it back", False),
        ("REVIEW_READY\nThe change is blocked on CI", False),
        # #14592: a verdict line that blocks refuses whatever marker precedes it.
        ("SOURCE_REVIEW_READY\nVERDICT: BLOCK 1cc13d3de7941b83f2488853e120fbdfd3d9cee5", False),
        ("SOURCE_REVIEW_READY\nVERDICT: BLOCKED 1cc13d3d", False),
        ("REVIEW_READY\n\n**Verdict:** block \u2014 two findings remain", False),
        ("REVIEW_READY\n- Verdict: request changes", False),
        ("REVIEW_READY\nVERDICT: REPAIR_REQUIRED", False),
        ("REVIEW_READY\nVerdict: not ready", False),
        ("REVIEW_READY\n```\nverdict: blocked\n```", False),
        ("SOURCE_REVIEW_READY\nVERDICT: APPROVE 1cc13d3de7941b83f2488853e120fbdfd3d9cee5", True),
        # #14603 supersedes #14592's approving-prose allowance on a verdict line: the
        # field's whole value must be APPROVE with an optional SHA, so approving prose
        # is not a verdict. The explanation belongs on its own line, where the ordinary
        # resolved-finding scan still reads it as neutral.
        ("REVIEW_READY\nVerdict: no blocking findings on this head.", False),
        ("REVIEW_READY\nNo blocking findings on this head.", True),
        ("REVIEW_READY\nThe verdict on the earlier block was reversed; the fix landed.", True),
        ("SOURCE_REVIEW_READY\nThe earlier verdict: BLOCK was cleared.", True),
        ('SOURCE_REVIEW_READY\nVERDICT: "BLOCK"', False),
        ("SOURCE_REVIEW_READY\nVERDICT: APPROVE / BLOCK", False),
        ("SOURCE_REVIEW_READY\nVERDICT: [BLOCK]", False),
        ("SOURCE_REVIEW_READY\nVERDICT: BLOCKED_PENDING_FIX", False),
        ("SOURCE_REVIEW_READY\nVERDICT: FAILURE", False),
        ("SOURCE_REVIEW_READY\nVERDICT: INCOMPLETE", False),
        ("REVIEW_READY\nVerdict: approve, nonblocking notes only.", True),
        ("SOURCE_REVIEW_READY\nVERDICT: BLOCKING", False),
        ("SOURCE_REVIEW_READY\n1. Verdict: BLOCK", False),
        ("SOURCE_REVIEW_READY\n_Verdict:_ BLOCK", False),
        ("SOURCE_REVIEW_READY\n2) __Verdict__: approve", True),
        ("SOURCE_REVIEW_READY\nVERDICT: approve, no block remains.", True),
        ("SOURCE_REVIEW_READY\nVERDICT: approve, non-blocking notes only.", True),
        ("SOURCE_REVIEW_READY\nVERDICT: approve - no failures.", True),
        ("SOURCE_REVIEW_READY\nVERDICT: no block remains. That is false.", False),
        ("SOURCE_REVIEW_READY\nVERDICT: it is false that no block remains.", False),
        ("SOURCE_REVIEW_READY\nVERDICT: approve, no  blocking findings.", True),
        ("SOURCE_REVIEW_READY\nVERDICT: approve, no `block` remains.", True),
        ("SOURCE_REVIEW_READY\nVERDICT: no block remains, but BLOCK on the docs.", False),
        ("SOURCE_REVIEW_READY\nVERDICT: no; BLOCK", False),
        ("SOURCE_REVIEW_READY\nVERDICT: no. BLOCK", False),
        ("SOURCE_REVIEW_READY\nVERDICT: no / BLOCK", False),
        ("SOURCE_REVIEW_READY\nVERDICT: no, BLOCK", False),
        ("SOURCE_REVIEW_READY\nVERDICT: no - BLOCK", False),
        ("SOURCE_REVIEW_READY\nVERDICT: not ready", False),
        ("SOURCE_REVIEW_READY\nVERDICT: NO-GO", False),
        ("REVIEW_READY \u2014 no findings", False),
        ("REVIEW_READY for the candidate, but repairs required", False),
        ("SOURCE_REVIEW_READY, but repairs required", False),
        ("REVIEW_READY\n```\nnot ready\n```\nChecked the oracle.", False),
        ("REVIEW_READY\n~~~\nRetracting this review\n~~~", False),
        ("REVIEW_READY \u2014 needs a fix", False),
        ("REVIEW_READY \u2014 cannot merge", False),
        ("REVIEW_READY \u2014 CI red", False),
        ("REVIEW_READY \u2014 wait for CI", False),
        ("REVIEW_READY \u2014 unverified", False),
        ("REVIEW_READY \u2014 WIP", False),
        ("REVIEW_READY \u2014 contingent on CI", False),
        ("REVIEW_READY \u2014 subject to change", False),
        ("REVIEW_READY\nDont merge", False),
        ("REVIEW_READY\nDon\u2019t merge", False),
        ("REVIEW_READY\nWait", False),
        ("REVIEW_READY\nRetracting", False),
        ("REVIEW_READY\nBlocker found", False),
        ("REVIEW_READY\nTests fail", False),
        ("REVIEW_READY\nNeeds work", False),
        ("REVIEW_READY\nBlocked.", False),
        ("REVIEW_READY\nStale", False),
        ("REVIEW_READY\nI do not approve", False),
        ("REVIEW_READY\n`REPAIR_REQUIRED`", False),
        ("REVIEW_READY\n## SUPERSEDED", False),
        ("REVIEW_READY\nDisposition: repair the oracle first", False),
        ("REVIEW_READY\n`REPAIR_REQUIRED`: fix the oracle", False),
        ("REVIEW_READY\n- `Disposition`: repair the oracle first", False),
        ("REVIEW_READY\n1. REPAIR_REQUIRED: repair oracle", False),
        ("REVIEW_READY\n1) REPAIR_REQUIRED: repair oracle", False),
        ("REVIEW_READY\n- [ ] REPAIR_REQUIRED: repair oracle", False),
        ("REVIEW_READY\n- [x] Disposition: REPAIR_REQUIRED", False),
        ("REVIEW_READY\n```\n1. REPAIR_REQUIRED: repair oracle\n```", False),
        ("REVIEW_READY\n1. The earlier `SOURCE_REVIEW_READY` was for the previous head.", True),
        # Fences cannot hide a state token, whatever shape the fenced text has.
        ('REVIEW_READY\n```json\n{"disposition":"REPAIR_REQUIRED"}\n```', False),
        ('REVIEW_READY\n```toml\nstate = "REPAIR_REQUIRED"\n```', False),
        # Declared field and table shapes state a disposition.
        ("REVIEW_READY\nFinal disposition: REPAIR_REQUIRED", False),
        ("REVIEW_READY\nCurrent disposition: REVIEW_INCOMPLETE", False),
        ("REVIEW_READY\n| Disposition | REPAIR_REQUIRED |", False),
        ("REVIEW_READY\n| PR | State |\n| --- | --- |\n| 14421 | REPAIR_REQUIRED |", False),
        # Any cell position, including the first and a sole cell.
        ("REVIEW_READY\n| State | Detail |\n| --- | --- |\n| REPAIR_REQUIRED | fix oracle |", False),
        ("REVIEW_READY\n| a | REPAIR_REQUIRED | b |", False),
        # A short field label whose value is a negative state token states it (#14592):
        # ``VERDICT: REPAIR_REQUIRED`` and ``Status: CHANGES_REQUESTED`` refuse.
        ("SOURCE_REVIEW_READY\nVERDICT: REPAIR_REQUIRED 1cc13d3d", False),
        ("SOURCE_REVIEW_READY\nVERDICT: CHANGES_REQUESTED 1cc13d3d", False),
        ("REVIEW_READY\nStatus: REPAIR_REQUIRED", False),
        ("REVIEW_READY\n- **Verdict:** `CHANGES_REQUESTED`", False),
        ("SOURCE_REVIEW_READY\nVERDICT: APPROVE 1cc13d3d", True),
        # Labels with punctuation and arrow or fullwidth separators (#14653 review).
        ("SOURCE_REVIEW_READY\nStatus (round 2): REPAIR_REQUIRED", False),
        ("SOURCE_REVIEW_READY\nVerdict, after the second thread: REPAIR_REQUIRED", False),
        ("SOURCE_REVIEW_READY\nStatus -> REPAIR_REQUIRED", False),
        ("SOURCE_REVIEW_READY\nVerdict\uff1aREPAIR_REQUIRED", False),
        # A positive value under a label is not a refusal (#14653 review).
        ("REVIEW_READY\n- **Status:** REVIEW_READY", True),
        ("REVIEW_READY\nStatus: REVIEW_READY", True),
        ("REVIEW_READY\n- **Status:** green", True),
        # A quoted label inside prose stays narration.
        ("REVIEW_READY\nThe earlier `Status: REPAIR_REQUIRED` review was superseded.", True),
        ("REVIEW_READY\n| REPAIR_REQUIRED |", False),
        ("REVIEW_READY\n| **`REPAIR_REQUIRED`** | fix oracle |", False),
        ("REVIEW_READY\n| Check | Result |\n| --- | --- |\n| fmt | pass |", True),
        # Narration that only mentions a state word is not a state line (#11566).
        ("SOURCE_REVIEW_READY - head 314f6893124dc719aabe2a4da3df6d5bf5f33ef5\n\n- One-line delta.\n\nThe earlier `SOURCE_REVIEW_READY` at c0d7341941 is superseded by this exact-head attestation.", True),
        ("REVIEW_READY\nThe previous run quoted `SOURCE_REVIEW_READY` in a later line and was refused.", True),
        ("REVIEW_READY\nThe admission script reads the review disposition from the first line.", True),
        # #14603: an explicit verdict field is a closed decision, not another prose
        # vocabulary. Only APPROVE with an optional head annotation is positive.
        ("SOURCE_REVIEW_READY\nVERDICT: BLOCK 1cc13d3de7941b83f2488853e120fbdfd3d9cee5", False),
        ("SOURCE_REVIEW_READY\n  VERDICT: ABSTAIN 1cc13d3d", False),
        ("SOURCE_REVIEW_READY\nVERDICT: APPROVE", True),
        ("SOURCE_REVIEW_READY\nVERDICT: APPROVE 1cc13d3de7941b83f2488853e120fbdfd3d9cee5", True),
        ("SOURCE_REVIEW_READY\nVERDICT: MAYBE", False),
        ("SOURCE_REVIEW_READY\nVERDICT:", False),
        ("SOURCE_REVIEW_READY\nVERDICT: APPROVE / BLOCK", False),
        ("SOURCE_REVIEW_READY\nVERDICT: APPROVE 1cc13d3d — no blocking findings on this head.", True),
        # #14603 review repair: the house marker review explains itself on the verdict
        # line. An APPROVE-led value that is not the exact form is neutral, so it cannot
        # veto the marker; a contradiction or a blocker phrase still refuses.
        ("SOURCE_REVIEW_READY\nVERDICT: APPROVE 1cc13d3de7941b83f2488853e120fbdfd3d9cee5 — no blocking findings on this head.", True),
        ("SOURCE_REVIEW_READY\nVERDICT: APPROVE, but the docs need work.", False),
        ("SOURCE_REVIEW_READY\nVERDICT: APPROVE — tests fail.", False),
        ("SOURCE_REVIEW_READY\nVERDICT: APPROVE — no code change needed.", True),
        # Narration that quotes an approving verdict line is not a negative.
        ("REVIEW_READY\n> VERDICT: APPROVE 1cc13d3d — no blocking findings on this head.", True),
        ("REVIEW_READY\nrestores the bare carrier and quotes \"VERDICT: APPROVE 1cc13d3d — no blocking findings on this head.\"", True),
        # A table header row names a column, not a disposition.
        ("SOURCE_REVIEW_READY\n| Verdict | Notes |\n| --- | --- |\n| APPROVE |", True),
        ("SOURCE_REVIEW_READY\n| Verdict | Notes |\n| --- | --- |", True),
        # #14603 review repair: a row whose value cell states a disposition is a
        # real verdict even above a delimiter row, so it must be kept and refused.
        ("SOURCE_REVIEW_READY\n| Verdict | BLOCK |\n| --- | --- |", False),
        ("SOURCE_REVIEW_READY\n| Verdict | ABSTAIN |\n| --- | --- |", False),
        ("SOURCE_REVIEW_READY\n| Verdict | not ready |\n| --- | --- |", False),
        # A row whose value cell is not a disposition is a header and states
        # nothing; REPAIR_REQUIRED is a disposition and must refuse.
        ("SOURCE_REVIEW_READY\n| Verdict | Value |\n| --- | --- |", True),
        ("SOURCE_REVIEW_READY\n| Verdict | Notes |\n| --- | --- |", True),
        ("SOURCE_REVIEW_READY\n| Verdict | Result |\n| --- | --- |", True),
        ("SOURCE_REVIEW_READY\n| Verdict | REPAIR_REQUIRED |\n| --- | --- |", False),
        ("SOURCE_REVIEW_READY\n| Verdict | CHANGES_REQUESTED |\n| --- | --- |", False),
        ("SOURCE_REVIEW_READY\n| Verdict | REVIEW_INCOMPLETE |\n| --- | --- |", False),
        # An unrecognised value is a real verdict, not a column label.
        ("SOURCE_REVIEW_READY\n| Verdict | Needs work |\n| --- | --- |", False),
        ("SOURCE_REVIEW_READY\n| Verdict | Denied |\n| --- | --- |", False),
        ("SOURCE_REVIEW_READY\n| Verdict | Unsafe |\n| --- | --- |", False),
        ("SOURCE_REVIEW_READY\n| Verdict | NO |\n| --- | --- |", False),
        # GFM permits an omitted leading pipe, so the same row without it must
        # keep the same disposition.
        ("SOURCE_REVIEW_READY\nField | Value\n--- | ---\nVerdict | BLOCK", False),
        ("SOURCE_REVIEW_READY\nVerdict | REPAIR_REQUIRED", False),
        ("SOURCE_REVIEW_READY\nVerdict | CHANGES_REQUESTED", False),
        ("SOURCE_REVIEW_READY\nVerdict | Value\n--- | ---", True),
        ("SOURCE_REVIEW_READY\nVerdict | Notes\n--- | ---", True),
        ("SOURCE_REVIEW_READY\nVERDICT: APPROVE 1cc13d3d\nNo blocking findings on this head.", True),
        ("SOURCE_REVIEW_READY\n- **Verdict:** ABSTAIN", False),
        ("SOURCE_REVIEW_READY\n```\nVERDICT: BLOCK\n```", False),
        ("SOURCE_REVIEW_READY\n| Field | Value |\n| --- | --- |\n| Verdict | BLOCK |", False),
        ("SOURCE_REVIEW_READY\n| Verdict | APPROVE 1cc13d3d |", True),
        # #14592: a GFM row may omit its trailing pipe, so the same row must not
        # change disposition by losing it, and an extra value cell is ambiguous.
        ("SOURCE_REVIEW_READY\n| Verdict | BLOCK", False),
        ("SOURCE_REVIEW_READY\n| Verdict | APPROVE 1cc13d3d", True),
        ("SOURCE_REVIEW_READY\n| Verdict | ABSTAIN", False),
        ("SOURCE_REVIEW_READY\n| Verdict | APPROVE 1cc13d3d | BLOCK |", False),
        ("SOURCE_REVIEW_READY\n| Verdict | APPROVE 1cc13d3d | BLOCK", False),
        ("SOURCE_REVIEW_READY\n| Verdict | BLOCK | approve |", False),
        ("SOURCE_REVIEW_READY\nThe earlier verdict: BLOCK was cleared.", True),
        # #15980: the five filler words the closed set omitted.
        ("SOURCE_REVIEW_READY\nNo new source blocker found.", True),
        (
            "SOURCE_REVIEW_READY\nNo new source blocker found; all three previous threads were resolved at readback.",
            True,
        ),
        ("SOURCE_REVIEW_READY\nNo other blocker found.", True),
        ("SOURCE_REVIEW_READY\nNo additional blocker found.", True),
        ("SOURCE_REVIEW_READY\nNo known blocker found.", True),
        ("SOURCE_REVIEW_READY\nNo outstanding blocker found.", True),
        # #15980: a quoted or blockquoted phrase is a citation, not a claim.
        (
            "SOURCE_REVIEW_READY\nThe earlier review said 'No blocker found.' That is false.",
            False,
        ),
        (
            "SOURCE_REVIEW_READY\nThe earlier review said 'No blocker found.'",
            False,
        ),
        ("SOURCE_REVIEW_READY\n> No blocker found.\n> That is false.", False),
        (
            "SOURCE_REVIEW_READY\nThe earlier review said 'No new source blocker found.' That is false.",
            False,
        ),
        # #15980: the widened filler must not hide a real blocker.
        (
            "SOURCE_REVIEW_READY\nNo new blocker found. The build is red.",
            False,
        ),
        # #15980: a same-line state token after a stripped phrase still refuses.
        ("SOURCE_REVIEW_READY\nNo blocker found. REPAIR_REQUIRED.", False),
        ("SOURCE_REVIEW_READY\nNo change is needed. REPAIR_REQUIRED.", False),
        # #15980: the widened filler must not strip a phrase whose remainder
        # reports a live defect in a form NEGATION did not cover before.
        (
            "SOURCE_REVIEW_READY\nNo new blocker found. The build still fails.",
            False,
        ),
        (
            "SOURCE_REVIEW_READY\nNo new blocker found. The test is still failing.",
            False,
        ),
        (
            "SOURCE_REVIEW_READY\nNo new blocker found. The fixture is still wrong.",
            False,
        ),
        (
            "SOURCE_REVIEW_READY\nNo new blocker found. The owner is still misattributed.",
            False,
        ),
        (
            "SOURCE_REVIEW_READY\nNo new blocker found. The golden still disagrees.",
            False,
        ),
        # #15980: the bare BLOCK and INCOMPLETE tokens are scoped to the
        # same-line guard and stay case-sensitive, so ordinary prose admits.
        ("SOURCE_REVIEW_READY\nThe block layout is unchanged.", True),
        ("SOURCE_REVIEW_READY\n```\nblock\n```", True),
        ("SOURCE_REVIEW_READY\nNo blocker found. BLOCK.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. INCOMPLETE.", False),
        # #15980: a bare BLOCK/INCOMPLETE line is a disposition, whatever the markup.
        ("SOURCE_REVIEW_READY\nBLOCK", False),
        ("SOURCE_REVIEW_READY\nBLOCK.", False),
        ("SOURCE_REVIEW_READY\n**BLOCK**", False),
        ("SOURCE_REVIEW_READY\n> BLOCK", False),
        ("SOURCE_REVIEW_READY\n- BLOCK", False),
        ("SOURCE_REVIEW_READY\nINCOMPLETE.", False),
        ("SOURCE_REVIEW_READY\n**INCOMPLETE**", False),
        ("SOURCE_REVIEW_READY\nBLOCK\nNo blocker found.", False),
        ("SOURCE_REVIEW_READY\nINCOMPLETE\nNo blocker found.", False),
        # #15980: a fenced uppercase token is a disposition; a fenced lowercase
        # "block" is ordinary prose and still admits.
        ("SOURCE_REVIEW_READY\n```\nBLOCK\n```", False),
        ("SOURCE_REVIEW_READY\n```\nINCOMPLETE\n```", False),
        ("SOURCE_REVIEW_READY\n```\nBLOCK: no\n```", False),
        # #15980: the property form keeps the phrase when the remainder has a
        # live defect in any form.
        (
            "SOURCE_REVIEW_READY\nNo new blocker found. The build is still red.",
            False,
        ),
        (
            "SOURCE_REVIEW_READY\nNo source blocker found. The build is still red.",
            False,
        ),
        (
            "SOURCE_REVIEW_READY\nNo blocker found. The CI is still broken.",
            False,
        ),
        (
            "SOURCE_REVIEW_READY\nNo blocker found. The build remains red.",
            False,
        ),
        (
            "SOURCE_REVIEW_READY\nNo blocker found. The build continues to be red.",
            False,
        ),
        (
            "SOURCE_REVIEW_READY\nNo blocker found. The suite is still incomplete.",
            False,
        ),
        (
            "SOURCE_REVIEW_READY\nNo blocker found. The gap is still reported.",
            False,
        ),
        (
            "SOURCE_REVIEW_READY\nNo blocker found. The owner is still unreadable.",
            False,
        ),
        # #15980: deliberate trade, these ordinary prose forms admit on main.
        (
            "SOURCE_REVIEW_READY\nThe earlier bot claim is still wrong.",
            False,
        ),
        (
            "SOURCE_REVIEW_READY\nThe Devin thread is still wrong about the receiver.",
            False,
        ),
        (
            "SOURCE_REVIEW_READY\nNo code change needed. The BLOCK was cleared.",
            False,
        ),
        # #15980: the Rust carrier's changed row, mirrored here.
        (
            "SOURCE_REVIEW_READY\nNo source blocker found. The fixture is still wrong.",
            False,
        ),
        # #15980: subject-agnostic remainder predicate, any subject plus a defect.
        ("SOURCE_REVIEW_READY\nNo blocker found. The suite is incomplete.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The suite is unreadable.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The gap is reported.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The suite is broken.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The lane is red.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The lane is failing.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The lane fails.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The run is broken.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The run is red.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The check is failing.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The check fails.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The job is broken.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The job is red.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The job fails.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The test is failing.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The tests are failing.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The tests are red.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build is incomplete.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build is unreadable.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build is reported.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The CI is incomplete.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The CI is unreadable.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The CI is reported.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The evidence is incomplete.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The evidence is unreadable.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The evidence is missing.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The evidence is absent.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The lane is stuck.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The lane is stalled.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The lane is hung.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The lane is dead.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The lane is down.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The lane is unavailable.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The lane is unreachable.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The lane is missing.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The lane is absent.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The lane is empty.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The lane is stale.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The lane is outdated.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The lane is revoked.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The lane is rejected.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The lane is nacked.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The lane is not green.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The lane is not passing.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The lane is not complete.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The lane is not done.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The lane is not finished.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The lane is not merged.", False),
        # #15980: must-admit controls for the subject-agnostic predicate.
        (
            "SOURCE_REVIEW_READY\nNo source blocker found. The old hosted result predates current main; the hosted lane has not run on this head.",
            True,
        ),
        ("SOURCE_REVIEW_READY\nNo blocker found. The block layout is unchanged.", True),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build is green.", True),
        ("SOURCE_REVIEW_READY\nNo blocker found. All checks pass.", True),
        ("SOURCE_REVIEW_READY\nNo blocker found. The tests pass.", True),
        ("SOURCE_REVIEW_READY\nNo blocker found. The suite is complete.", True),
        ("SOURCE_REVIEW_READY\nNo blocker found. No changes needed.", True),
        ("SOURCE_REVIEW_READY\nNo source blocker found.", True),
        ("SOURCE_REVIEW_READY\nNo code change needed.", True),
        # #15980: broader defect vocabulary, adjectives and verbs.
        ("SOURCE_REVIEW_READY\nNo blocker found. The suite crashes.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The suite is crashing.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The suite is not working.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The suite is not yet green.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The suite is still not green.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The suite is corrupt.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The suite is invalid.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The suite is misconfigured.", False),
        # #15980: homograph exceptions, benign in context.
        ("SOURCE_REVIEW_READY\nNo blocker found. The lane is down to the last check.", True),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build is down to one job.", True),
        ("SOURCE_REVIEW_READY\nNo blocker found. The queue is empty.", True),
        ("SOURCE_REVIEW_READY\nNo blocker found. The backlog is empty.", True),
        ("SOURCE_REVIEW_READY\nNo blocker found. The queue is empty and the lane is green.", True),
        ("SOURCE_REVIEW_READY\nNo blocker found. The result is reported in the run log.", True),
        # #15980: the same words stay defects for the other subjects.
        ("SOURCE_REVIEW_READY\nNo blocker found. The evidence is empty.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The diff is empty.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The gap is still reported.", False),
        # #15980: auxiliary negation, has/have/had/did/do/does/is/are/was/were + not.
        ("SOURCE_REVIEW_READY\nNo blocker found. The build is not fully green.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build has not been green.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build has not passed.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build did not pass.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build didn't pass.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The tests have not run.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The lane has not finished.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build is not yet green.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build is not yet passing.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build is not yet done.", False),
        # #15980: "has not been <participle>" for the defect vocabulary.
        ("SOURCE_REVIEW_READY\nNo blocker found. The build has not been tested.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build has not been verified.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build has not been reviewed.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build has not been qualified.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build has not been checked.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build has not been validated.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build has not been confirmed.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build has not been deployed.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build has not been released.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build has not been shipped.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build has not been landed.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build has not been completed.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build has not been finished.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build has not been ready.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build has not been working.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build has not been functional.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build has not been operational.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build has not been available.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build has not been reachable.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build has not been responsive.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build has not been stable.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build has not been healthy.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build has not been correct.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build has not been valid.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build has not been sound.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build has not been solid.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build has not been clean.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build has not been covered.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build has not been documented.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build has not been recorded.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build has not been noted.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build has not been described.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build has not been explained.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build has not been linked.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build has not been attached.", False),
        ("SOURCE_REVIEW_READY\nNo blocker found. The build has not been included.", False),
        # #15980: the #15525 benign negations still admit.
        (
            "SOURCE_REVIEW_READY\nNo source blocker found. The old hosted result is not native composed-tree proof.",
            True,
        ),
        (
            "SOURCE_REVIEW_READY\nNo source blocker found. I did not rerun the hosted lane.",
            True,
        ),
        # #15980: "still fails" is subject-anchored, so narration admits.
        ("SOURCE_REVIEW_READY\na wrongly gated control still fails", True),
        ("SOURCE_REVIEW_READY\nA `>` redirect's CRLF therefore still fails", True),
        ("SOURCE_REVIEW_READY\na UTF-16 redirect still fails it on CRLF", True),
        ("SOURCE_REVIEW_READY\nscalar roles still fail (existing tests)", True),
        ("SOURCE_REVIEW_READY\nwhich is still an error and still fail-closed", True),
        (
            "SOURCE_REVIEW_READY\nIt still fails when no string value carries the missing root",
            True,
        ),
        # #17158: a standalone bare defect line refuses for every subject in
        # the "still" list, not only tests, build and ci.
        ("SOURCE_REVIEW_READY\nThe lane fails.", False),
        ("SOURCE_REVIEW_READY\nThe check fails.", False),
        ("SOURCE_REVIEW_READY\nThe job failed.", False),
        ("SOURCE_REVIEW_READY\nThe suite is broken.", False),
        ("SOURCE_REVIEW_READY\nThe pipeline is red.", False),
        ("SOURCE_REVIEW_READY\nThe gate is incomplete.", False),
        ("SOURCE_REVIEW_READY\nTests are failing.", False),
        ("SOURCE_REVIEW_READY\nThe lane is not yet green.", False),
        ("SOURCE_REVIEW_READY\nThe check has not passed.", False),
        ("REVIEW_READY\nThe run fails.", False),
        # #15980: standalone defect lines, the subject-anchored form now covers
        # probe/fixture/golden/mutant/assertion.
        ("SOURCE_REVIEW_READY\nThe probe still fails.", False),
        ("SOURCE_REVIEW_READY\nThe fixture still fails.", False),
        ("SOURCE_REVIEW_READY\nThe golden still fails.", False),
        ("SOURCE_REVIEW_READY\nThe mutant still fails.", False),
        ("SOURCE_REVIEW_READY\nThe assertion still fails.", False),
        # #15980: benign combined shapes, the homograph narrowings cover these.
        (
            "SOURCE_REVIEW_READY\nNo blocker found. The result is reported in the summary.",
            True,
        ),
        ("SOURCE_REVIEW_READY\nNo blocker found. The cache is empty.", True),
        (
            "SOURCE_REVIEW_READY\nNo blocker found. The lane is down for maintenance.",
            True,
        ),
    ]
    for body, expected in cases:
        actual = comment_body_ready(body)
        assert actual == expected, f"body={body!r} expected={expected} actual={actual}"

    # #14728: a mis-formatted positive marker is neutral, so it cannot block
    # another login's marker or the description carrier. A contradicting tail
    # still refuses.
    sha = "1cc13d3de7941b83f2488853e120fbdfd3d9cee5"
    for body, ready, negative in (
        ("SOURCE_REVIEW_READY", True, False),
        ("REVIEW_READY", True, False),
        (f"REVIEW_READY {sha}", False, False),
        (f"REVIEW_READY - {sha}", False, False),
        (f"REVIEW_READY head {sha}", False, False),
        (f"REVIEW_READY - head {sha}", True, False),
        ("REVIEW_READY: no", False, True),
        (f"REVIEW_READY - {sha} pending the fix", False, True),
        (f"REVIEW_READY - {sha}\nREPAIR_REQUIRED", False, True),
        # Main already reads a mis-formatted marker followed by a plain-English
        # blocker as a stated negative; the neutral tail must not erase that.
        (f"REVIEW_READY - {sha}\nThe build is red.", False, True),
    ):
        actual_ready = comment_body_ready(body)
        actual_negative = comment_body_negative(body)
        assert actual_ready == ready, (
            f"body={body!r} expected ready={ready} actual={actual_ready}"
        )
        assert actual_negative == negative, (
            f"body={body!r} expected negative={negative} actual={actual_negative}"
        )

    head = "a" * 40
    other = "b" * 40
    review = lambda **kw: {
        "user": {"login": "reviewer"},
        "author_association": "MEMBER",
        "submitted_at": "2026-10-15T01:00:00Z",
        **kw,
    }
    assert not reviews_allow_source_attestation(
        [
            review(
                state="COMMENTED",
                commit_id=head,
                submitted_at="2026-10-15T01:00:01Z",
                body="SOURCE_REVIEW_READY",
                author_association="NONE",
            )
        ],
        head=head,
    )
    assert not reviews_allow_source_attestation(
        [review(state="APPROVED", commit_id=head, author_association="CONTRIBUTOR")],
        head=head,
    )
    assert reviews_allow_source_attestation(
        [review(state="APPROVED", commit_id=head)], head=head
    )
    # #14578: no positive carrier bypasses another reviewer's unresolved
    # negative, even if the objecting reviewer later posts a neutral reply.
    negative = review(state="COMMENTED", commit_id=head, id=2,
                      submitted_at="2026-10-15T01:00:02Z", body="REPAIR_REQUIRED")
    neutral = review(state="COMMENTED", commit_id=head, id=3,
                     submitted_at="2026-10-15T01:00:03Z", body="")
    for state, body in [("APPROVED", ""), ("COMMENTED", "SOURCE_REVIEW_READY")]:
        positive = review(state=state, commit_id=head, id=1, body=body,
                          user={"login": "other"})
        assert not reviews_allow_source_attestation(
            [positive, negative, neutral], head=head
        )
    assert reviews_allow_source_attestation(
        [negative, neutral, review(state="APPROVED", commit_id=head, id=4,
                                   submitted_at="2026-10-15T01:00:04Z")],
        head=head,
    )
    # Another trusted reviewer's later negative comment refuses despite a ready comment.
    assert not reviews_allow_source_attestation(
        [
            review(state="COMMENTED", commit_id=head, id=1, body="REVIEW_READY",
                   submitted_at="2026-10-15T01:00:01Z"),
            review(state="COMMENTED", commit_id=head, id=2, body="REPAIR_REQUIRED",
                   submitted_at="2026-10-15T01:00:02Z", user={"login": "other"}),
        ],
        head=head,
    )
    # Plain chatter from another reviewer stays neutral.
    assert reviews_allow_source_attestation(
        [
            review(state="COMMENTED", commit_id=head, id=1, body="REVIEW_READY",
                   submitted_at="2026-10-15T01:00:01Z"),
            review(state="COMMENTED", commit_id=head, id=2, body="Looks fine to me",
                   submitted_at="2026-10-15T01:00:02Z", user={"login": "other"}),
        ],
        head=head,
    )
    # #14728: a later neutral, empty or prose review from the same login must not
    # erase that login's marker; a later stated review still supersedes it.
    marker = review(state="COMMENTED", commit_id=head, id=1, body="REVIEW_READY",
                    submitted_at="2026-10-15T01:00:01Z")
    for body in ("Thanks, will look.", f"Exact-head review (head {head})", ""):
        assert reviews_allow_source_attestation(
            [
                marker,
                review(state="COMMENTED", commit_id=head, id=2, body=body,
                       submitted_at="2026-10-15T01:00:02Z"),
            ],
            head=head,
        ), body
    assert not reviews_allow_source_attestation(
        [
            marker,
            review(state="COMMENTED", commit_id=head, id=2, body="REPAIR_REQUIRED",
                   submitted_at="2026-10-15T01:00:02Z"),
        ],
        head=head,
    )
    # #14728: a plain-English blocker supersedes the marker even though it is
    # neither ready nor negative.
    for body in ("do not merge", "The build is red."):
        assert not reviews_allow_source_attestation(
            [
                marker,
                review(state="COMMENTED", commit_id=head, id=2, body=body,
                       submitted_at="2026-10-15T01:00:02Z"),
            ],
            head=head,
        ), body
    # A body supersedes the marker unless it is inert. Chatter, an empty body and
    # a mis-formatted marker that `marker_line_neutral` scores neutral add
    # nothing, so the earlier marker survives them. Any other body, including
    # plain prose, supersedes fail-closed.
    for body in (
        f"REVIEW_READY {sha}",
        f"REVIEW_READY - {sha}",
        f"REVIEW_READY head {sha}",
        "No code change needed.",
    ):
        assert reviews_allow_source_attestation(
            [
                marker,
                review(state="COMMENTED", commit_id=head, id=2, body=body,
                       submitted_at="2026-10-15T01:00:02Z"),
            ],
            head=head,
        ), body
    for body in (
        "I don't think this is right.",
        "This is wrong.",
        "I have concerns about the selection change.",
        "This will regress the queue.",
        "LGTM",
        "Looks good.",
        "Nice work.",
        "Thanks for the explanation.",
        f"REVIEW_READY {sha}\n\nThe evidence is weak.",
        f"REVIEW_READY {sha}\n\nI have concerns about the oracle.",
    ):
        assert not reviews_allow_source_attestation(
            [
                marker,
                review(state="COMMENTED", commit_id=head, id=2, body=body,
                       submitted_at="2026-10-15T01:00:02Z"),
            ],
            head=head,
        ), body
    # A login whose latest statement is a blocker vetoes, whatever another login
    # posts later.
    assert not reviews_allow_source_attestation(
        [
            review(state="COMMENTED", commit_id=head, id=1, body="REPAIR_REQUIRED",
                   submitted_at="2026-10-15T01:00:01Z"),
            review(state="COMMENTED", commit_id=head, id=2, body="The build is red.",
                   submitted_at="2026-10-15T01:00:02Z"),
            review(state="COMMENTED", commit_id=head, id=3, body="SOURCE_REVIEW_READY",
                   submitted_at="2026-10-15T01:00:03Z", user={"login": "other"}),
        ],
        head=head,
    )
    # A blocker alone, with no prior negative, does not veto another login.
    assert reviews_allow_source_attestation(
        [
            review(state="COMMENTED", commit_id=head, id=1, body="The build is red.",
                   submitted_at="2026-10-15T01:00:01Z"),
            review(state="COMMENTED", commit_id=head, id=2, body="SOURCE_REVIEW_READY",
                   submitted_at="2026-10-15T01:00:02Z", user={"login": "other"}),
        ],
        head=head,
    )
    # A hedged approve is not inert, so it supersedes the marker fail-closed;
    # the hedge design is #14770.
    for tail in ("pending the fix", "after the rebase", "once CI passes", "if the shards pass"):
        body = f"VERDICT: APPROVE {head} \u2014 {tail}"
        assert not reviews_allow_source_attestation(
            [
                marker,
                review(state="COMMENTED", commit_id=head, id=2, body=body,
                       submitted_at="2026-10-15T01:00:02Z"),
            ],
            head=head,
        ), body
    # #14728 review: a tail with a character outside the commit-reference
    # grammar is negative, not neutral, so it vetoes another login's marker.
    emoji = f"REVIEW_READY {sha} \u274c"
    assert comment_body_negative(emoji)
    assert not reviews_allow_source_attestation(
        [
            review(state="COMMENTED", commit_id=head, id=1, body=emoji,
                   submitted_at="2026-10-15T01:00:01Z"),
            review(state="COMMENTED", commit_id=head, id=2, body="SOURCE_REVIEW_READY",
                   submitted_at="2026-10-15T01:00:02Z", user={"login": "other"}),
        ],
        head=head,
    )
    # #14728 review: a later native withdrawal supersedes the marker.
    approval = review(state="APPROVED", commit_id=head, id=2,
                      submitted_at="2026-10-15T01:01:00Z")
    dismissed = review(state="DISMISSED", commit_id=head, id=3,
                       submitted_at="2026-10-15T01:02:00Z")
    assert not reviews_allow_source_attestation(
        [marker, approval, dismissed], head=head
    )
    assert reviews_allow_source_attestation([marker], head=head)
    # #14728 finding: a later same-login COMMENTED body only clears that login's
    # negative when it is trusted and posted at the admitted head. A body written
    # for an earlier head, or by an untrusted association, cannot withdraw a
    # statement made at this head. The APPROVED branch already carries the guard.
    negative = review(state="COMMENTED", commit_id=head, id=1, body="REPAIR_REQUIRED",
                      submitted_at="2026-10-15T01:00:01Z")
    later_marker = review(state="COMMENTED", commit_id=head, id=3, body="SOURCE_REVIEW_READY",
                          submitted_at="2026-10-15T01:00:03Z", user={"login": "other"})
    assert not reviews_allow_source_attestation([negative, later_marker], head=head)
    for wrong_head_or_trust in (
        review(state="COMMENTED", commit_id=other, id=2, body="SOURCE_REVIEW_READY",
               submitted_at="2026-10-15T01:00:02Z"),
        review(state="COMMENTED", commit_id=head, id=2, body="SOURCE_REVIEW_READY",
               author_association="NONE", submitted_at="2026-10-15T01:00:02Z"),
    ):
        assert not reviews_allow_source_attestation(
            [negative, wrong_head_or_trust, later_marker], head=head
        )
    assert reviews_allow_source_attestation(
        [
            negative,
            review(state="COMMENTED", commit_id=head, id=2, body="SOURCE_REVIEW_READY",
                   submitted_at="2026-10-15T01:00:02Z"),
            later_marker,
        ],
        head=head,
    )
    # Another reviewer's prose that names a state and retracts it still refuses, while
    # prose that only quotes a state word is narration (#11566).
    for body, allowed in (
        ("Tests fail here, so the earlier REVIEW_READY is withdrawn.", False),
        ("`REPAIR_REQUIRED`: fix the oracle", False),
        ("1. REPAIR_REQUIRED: repair oracle", False),
        ("1) REPAIR_REQUIRED: repair oracle", False),
        ("- [ ] REPAIR_REQUIRED: repair oracle", False),
        ("- [ ] Disposition: REPAIR_REQUIRED", False),
        ('```json\n{"disposition":"REPAIR_REQUIRED"}\n```', False),
        ("Final disposition: REPAIR_REQUIRED", False),
        ("| Disposition | REPAIR_REQUIRED |", False),
        ("| REPAIR_REQUIRED | fix oracle |", False),
        ("| REPAIR_REQUIRED |", False),
        ("VERDICT: CHANGES_REQUESTED 1cc13d3d", False),
        ("The earlier `SOURCE_REVIEW_READY` was for the previous head.", True),
        ("VERDICT: BLOCK 1cc13d3de7941b83f2488853e120fbdfd3d9cee5", False),
        ("VERDICT: ABSTAIN", False),
        ("VERDICT: APPROVE 1cc13d3de7941b83f2488853e120fbdfd3d9cee5", True),
        ("| Verdict | BLOCK |", False),
        ("| Verdict | APPROVE 1cc13d3de7941b83f2488853e120fbdfd3d9cee5 |", True),
        ("| Verdict | BLOCK", False),
        ("| Verdict | APPROVE 1cc13d3de7941b83f2488853e120fbdfd3d9cee5", True),
        ("| Verdict | APPROVE 1cc13d3de7941b83f2488853e120fbdfd3d9cee5 | BLOCK |", False),
    ):
        assert reviews_allow_source_attestation(
            [
                review(state="COMMENTED", commit_id=head, id=1, body="REVIEW_READY",
                       submitted_at="2026-10-15T01:00:01Z"),
                review(state="COMMENTED", commit_id=head, id=2, body=body,
                       submitted_at="2026-10-15T01:00:02Z", user={"login": "other"}),
            ],
            head=head,
        ) is allowed, body
    # A decisive review without submitted_at cannot be ordered, so refuse.
    assert not reviews_allow_source_attestation(
        [review(state="APPROVED", commit_id=head, submitted_at=None)], head=head
    )
    line = f"Source review: REVIEW_READY {head}"
    body_cases: list[tuple[str, bool]] = [
        (line, True),
        (f"Source review: SOURCE_REVIEW_READY {head}", True),
        (f"## Summary\n\n- change\n\n{line}\n\n## Proof\n", True),
        (f"source review:   REVIEW_READY {head}  ", True),
        ("Source review:", False),  # unfilled template
        (f"Source review:\n{line}", True),  # the empty template line is not a value
        (f"Source review: REVIEW_READY {other}", False),  # another head
        (f"Source review: REVIEW_READY {head[:12]}", False),  # abbreviated
        (f"Source review: REVIEW_READY {head.upper()}", False),
        ("Source review: REVIEW_READY", False),
        (f"Source review: REVIEW_INCOMPLETE {head}", False),
        (f"Source review: REVIEW_READY {head} pending CI", False),
        (f"Source review: not REVIEW_READY {head}", False),
        (f"{line}\nSource review: REVIEW_INCOMPLETE", False),  # contradicting second line
        (f"{line}\n{line}", False),  # exactly one filled line
        (f" {line}", False),  # not column zero
        (f"> {line}", False),
        (f"- {line}", False),
        (f"`{line}`", False),
        (f"```\n{line}\n```", False),
        (f"{line}\n```\nSource review: REVIEW_INCOMPLETE\n```", False),
        (f"<!-- {line} -->", False),
        (f"<!-- unclosed\n{line}", False),
        (f"Prior source review: REVIEW_READY {head}", False),
        (f"{line}\ndisposition: REPAIR_REQUIRED", False),  # competing state field
        # #8157: a separate state line competes with the description marker
        # in either order. An inline reference to the same state is narration.
        (f"> Example\n{line}", False),  # lazy continuation of a quoted paragraph
        (f"> Example\nMore text.\n{line}", False),
        (f"> Example\n> # Title\n{line}", True),
        (f"> Example\n> ---\n{line}", True),
        (f"> Example\n**Source review:** REVIEW_READY {head}", False),
        (f"> Example\n\n**Source review:** REVIEW_READY {head}", True),
        (f"<blockquote>\n\n{line}\n\n</blockquote>", False),
        (f"<pre><code>\n{line}\n</code></pre>", False),
        (f"<blockquote>\nA quote\n</blockquote>\n{line}", True),
        (f"The notes mention `<blockquote>`.\n{line}", True),
        (f"<blockquote>\n\nThe tag is `</blockquote>`.\n\n{line}\n\n</blockquote>", False),
        (f"<blockquote>\n\nUse `<code>`.\n\n</blockquote>\n\n{line}", True),
        (f"<blockquote\n cite=\"source\">\n\n{line}\n\n</blockquote>", False),
        (f"<blockquote>\n</blockquote><pre>\n{line}\n</pre>", False),
        (f"<pre><code>fixture</code></pre>\n{line}", True),
        (f"1. > Example\n{line}", False),
        (f"> Example\n\n{line}", True),
        (f"> Example\n## Decision\n{line}", True),
        (f"> Example\n```\ncode\n```\n{line}", True),
        (f"> Example\n---\n{line}", True),
        (f">\n{line}", True),
        (f"{line}\n> Source review: REVIEW_INCOMPLETE", False),
        (f"{line}\n- Source review: REVIEW_READY {other}", False),
        (f"{line}\n_REPAIR_REQUIRED_", False),
        (f"> Example\n>     # Not a heading\n{line}", False),
        (f"10. Example\n    > Context\n{line}", False),
        (f"{line}\n> ```toml\n> state = \"REPAIR_REQUIRED\"\n> ```", False),
        (f"{line}\n1. Parent\n   - ```\n     state = \"REPAIR_REQUIRED\"\n     ```", False),
        (f"{line}\n```html\n<!-- REPAIR_REQUIRED -->\n```", False),
        (f"{line}\n<!-- REPAIR_REQUIRED -->", True),
        (f"{line}\n> We tested REPAIR_REQUIRED in a fixture.", True),
        (f"{line}\n| Verdict | Notes |\n```\nnon-table\n```\n| --- | --- |", False),
        (f"{line}\n_REPAIR_REQUIRED_ until CI passes.", False),
        (f"{line}\nNot _REVIEW_READY_ until fixed.", False),
        (f"{line}\n*Not* REVIEW_READY", False),
        (f"{line}\n_No longer_ REVIEW_READY", False),
        (f"{line}\n_REVIEW_READY_INPUT_ is a fixture.", True),
        (f"> ```\n> Ordinary example\n> ```\n{line}", True),
        (f"- > Quoted\n    # Heading\n\n{line}", True),
        (f"> Not yet `REVIEW_READY`\n\n{line}", False),
        (f"{line}\nThe fixture says `not REVIEW_READY`.", True),
        (f"{line}\nREPAIR_REQUIRED", False),
        (f"> REVIEW_INCOMPLETE\r\n{line}", False),
        (f"{line}\n- [x] `SOURCE_REVIEW_SUPERSEDED`", False),
        (f"{line}\n```\nREVIEW_WITHDRAWN\n```", False),
        (f'{line}\n```json\n{{"disposition":"REPAIR_REQUIRED"}}\n```', False),
        (f'{line}\n> {{"disposition":"REVIEW_INCOMPLETE"}}', False),
        (f'{line}\nA fixture used {{"disposition":"REPAIR_REQUIRED"}}.', True),
        (f"{line}\n~~~\nmy_REVIEW_READY_input\n~~~", True),
        (f"{line}\nREVIEW_READY", False),
        (f"{line}\nNo longer SOURCE_REVIEW_READY. REPAIR_REQUIRED.", False),
        (f"{line}\nNot REVIEW_READY.", False),
        (f"{line}\nThe previous review is superseded.", True),
        (f"{line}\nThe example used `REPAIR_REQUIRED` as a fixture.", True),
        (f"{line}\nREVIEW_READY_EXAMPLE is a test name.", True),
        (f"{line}\nThe release is not ready.", True),
        (f"{line}\n- **Disposition:** REVIEW_INCOMPLETE", False),
        (f"{line}\n> disposition: REVIEW_READY", False),  # ambiguous even when positive
        (f"{line}\n```\ndisposition: REPAIR_REQUIRED\n```", False),
        (f"{line}\n1. disposition: REPAIR_REQUIRED", False),
        (f"{line}\n1) disposition: REPAIR_REQUIRED", False),
        (f"{line}\n- [ ] disposition: REPAIR_REQUIRED", False),
        (f"{line}\n- [x] Disposition: REVIEW_READY", False),  # ambiguous even when positive
        (f"{line}\n1. Recorded the earlier disposition in the issue.", True),
        (f"{line}\nFinal disposition: REPAIR_REQUIRED", False),
        (f"{line}\nCurrent disposition: REVIEW_INCOMPLETE", False),
        (f"{line}\n| Disposition | REPAIR_REQUIRED |", False),
        (f"{line}\n| PR | State |\n| --- | --- |\n| 14421 | REPAIR_REQUIRED |", False),
        (f"{line}\n| REPAIR_REQUIRED | fix oracle |", False),
        (f"{line}\n| REPAIR_REQUIRED |", False),
        (f"{line}\n| a | REVIEW_READY | b |", False),  # ambiguous even when positive
        (f"{line}\n| Verdict | BLOCK |", False),
        # #14592: the same competing row without the optional trailing pipe.
        (f"{line}\n| Verdict | BLOCK", False),
        (f"{line}\n| Verdict | APPROVE {head}", False),
        (f"{line}\nVERDICT: APPROVE", False),
        # #14603 review repair: a Verdict column header is not a competing field.
        (f"{line}\n| Verdict | Notes |\n| --- | --- |\n| APPROVE |", True),
        # A Verdict row whose value cell is a disposition is not a header, so it
        # competes with the description carrier and attests nothing.
        (f"{line}\n| Verdict | REPAIR_REQUIRED |\n| --- | --- |", False),
        (f"{line}\n| Verdict | Value |\n| --- | --- |", True),
        # The same rows without the optional leading pipe.
        (f"{line}\nVerdict | BLOCK", False),
        (f"{line}\nVerdict | REPAIR_REQUIRED", False),
        (f"{line}\nVerdict | Value\n--- | ---", True),
        (f"{line}\n| Check | Result |\n| --- | --- |\n| fmt | pass |", True),
        (f"{line}\nAccepted winner and losing candidate disposition (when decided): none", True),
        ("", False),
    ]
    # Markdown decides block structure before interpreting emphasis and
    # entities. Each lookalike stays in the paragraph until a blank line.
    for continuation in (
        "> **# Title**",
        "> __# Title__",
        "> **---**",
        "> &#35; Title",
        ">\t\t# Title",
        ">     ```\n>     code\n>     ```",
        ">     ~~~\n>     code\n>     ~~~",
        "    ```\n    code\n    ```",
    ):
        prefix = f"> Example\n{continuation}\n"
        body_cases.extend([(prefix + line, False), (prefix + "\n" + line, True)])
    for body, expected in body_cases:
        actual = body_attests_head(body, head)
        assert actual == expected, f"pr body={body!r} expected={expected} actual={actual}"
    assert not body_attests_head(line, "")
    assert not body_attests_head(f"Source review: REVIEW_READY {head[:7]}", head[:7])

    repo = {"repo": {"full_name": "owner/name"}}
    pull = lambda **kw: {
        "author_association": "MEMBER",
        "head": {"sha": head, **repo},
        "base": dict(repo),
        "body": line,
        **kw,
    }
    assert reviews_allow_source_attestation([], head=head, pull=pull())
    assert not reviews_allow_source_attestation([], head=head, pull=None)
    # A trusted reviewer's current negative state line refuses the description carrier
    # whatever list markup leads it (#11566); narration does not.
    for body, allowed in (
        ("1. REPAIR_REQUIRED: repair oracle", False),
        ("1) REPAIR_REQUIRED: repair oracle", False),
        ("- [ ] REPAIR_REQUIRED: repair oracle", False),
        ("- [ ] Disposition: REPAIR_REQUIRED", False),
        ("- REPAIR_REQUIRED: repair oracle", False),
        ('```json\n{"disposition":"REPAIR_REQUIRED"}\n```', False),
        ('```toml\nstate = "REPAIR_REQUIRED"\n```', False),
        ("Current disposition: REVIEW_INCOMPLETE", False),
        ("| Disposition | REPAIR_REQUIRED |", False),
        ("| REPAIR_REQUIRED | fix oracle |", False),
        ("| REPAIR_REQUIRED |", False),
        ("The earlier `SOURCE_REVIEW_READY` was for the previous head.", True),
    ):
        assert reviews_allow_source_attestation(
            [review(state="COMMENTED", commit_id=head, id=3, body=body,
                    submitted_at="2026-10-15T01:00:03Z", user={"login": "other"})],
            head=head,
            pull=pull(),
        ) is allowed, body
    assert not reviews_allow_source_attestation([], head=head)
    for association in ("NONE", "CONTRIBUTOR", "FIRST_TIME_CONTRIBUTOR", ""):
        assert not reviews_allow_source_attestation(
            [], head=head, pull=pull(author_association=association)
        ), association
    # A fork head is never read, whatever its description says.
    assert not reviews_allow_source_attestation(
        [], head=head, pull=pull(head={"sha": head, "repo": {"full_name": "fork/name"}})
    )
    assert not reviews_allow_source_attestation(
        [], head=head, pull=pull(head={"sha": head, "repo": None})
    )
    # The live head moved after the description was written.
    assert not reviews_allow_source_attestation(
        [], head=head, pull=pull(head={"sha": other, **repo})
    )
    assert not reviews_allow_source_attestation([], head=other, pull=pull())
    # The description is a carrier only: every review refusal still applies.
    assert not reviews_allow_source_attestation(
        [review(state="CHANGES_REQUESTED", commit_id=head, body="")], head=head, pull=pull()
    )
    assert not reviews_allow_source_attestation(
        [review(state="COMMENTED", commit_id=head, body="REPAIR_REQUIRED")],
        head=head,
        pull=pull(),
    )
    assert not reviews_allow_source_attestation(
        [review(state="APPROVED", commit_id=head, submitted_at=None)], head=head, pull=pull()
    )
    # A neutral current-head comment (a thread reply creates an empty one) no longer
    # hides the attestation, and an older-head ready review does not supply one.
    assert reviews_allow_source_attestation(
        [review(state="COMMENTED", commit_id=head, body="")], head=head, pull=pull()
    )
    assert not reviews_allow_source_attestation(
        [review(state="COMMENTED", commit_id=other, body="REVIEW_READY")],
        head=head,
        pull=pull(body="Source review:"),
    )
    # A reviewer's negative statement outlives their own later neutral reply: the
    # description cannot stand in for the retraction they never made.
    stamp = lambda n: f"2026-10-15T01:00:0{n}Z"
    negative_then_reply = [
        review(id=1, state="COMMENTED", commit_id=head, body="REPAIR_REQUIRED", submitted_at=stamp(1)),
        review(id=2, state="COMMENTED", commit_id=head, body="", submitted_at=stamp(2)),
    ]
    assert not reviews_allow_source_attestation(negative_then_reply, head=head, pull=pull())
    assert not reviews_allow_source_attestation(negative_then_reply, head=head)
    # The same reviewer replacing it with a ready statement lifts it; a negative one on
    # an earlier head never applied to this head.
    assert reviews_allow_source_attestation(
        negative_then_reply
        + [review(id=3, state="COMMENTED", commit_id=head, body="REVIEW_READY", submitted_at=stamp(3))]
        + [review(id=4, state="COMMENTED", commit_id=head, body="", submitted_at=stamp(4))],
        head=head,
        pull=pull(),
    )
    assert reviews_allow_source_attestation(
        [
            review(id=1, state="COMMENTED", commit_id=other, body="REPAIR_REQUIRED", submitted_at=stamp(1)),
            review(id=2, state="COMMENTED", commit_id=head, body="", submitted_at=stamp(2)),
        ],
        head=head,
        pull=pull(),
    )

    # #8157 VERDICT carrier: an exact column-zero first line states the
    # disposition, so an automated verdict review no longer supersedes an
    # earlier marker from the same login as neutral chatter (#14652, #13898).
    vstamp = lambda n: f"2026-10-15T02:00:0{n}Z"
    verdict_approve = f"VERDICT: APPROVE {head}"
    verdict_block = f"VERDICT: BLOCK {head}"
    vreview = lambda **kw: review(state="COMMENTED", commit_id=head, **kw)
    assert comment_body_verdict_ready(verdict_approve, head)
    assert not comment_body_verdict_ready(verdict_approve, other)
    assert not comment_body_verdict_ready(f"VERDICT: APPROVE {head[:12]}", head)
    assert not comment_body_verdict_ready(f" VERDICT: APPROVE {head}", head)
    # The observed automated form carries an em-dash tail with no blocker text.
    assert comment_body_verdict_ready(
        f"VERDICT: APPROVE {head} \u2014 no blocking findings on this head.", head
    )
    assert not comment_body_verdict_ready(
        f"VERDICT: APPROVE {head} \u2014 repairs required", head
    )
    # A conditional tail defers the disposition, so it attests nothing.
    assert not comment_body_verdict_ready(
        f"VERDICT: APPROVE {head} \u2014 pending security review", head
    )
    assert not comment_body_verdict_ready(
        f"VERDICT: APPROVE {head} \u2014 subject to CI", head
    )
    # A carrier body that also names a positive marker later is still a
    # carrier: its own later-line screening, not the marker veto, decides.
    assert comment_body_verdict_ready(f"{verdict_approve}\n\nSOURCE_REVIEW_READY", head)
    assert not comment_body_verdict_ready(f"{verdict_approve}\n\nREPAIR_REQUIRED", head)
    assert comment_body_verdict_negative(
        f"VERDICT: BLOCK {head} \u2014 one finding remains open"
    )
    assert comment_body_verdict_negative(verdict_block)
    assert comment_body_verdict_negative("VERDICT: BLOCK")
    assert comment_body_verdict_negative(f"VERDICT: BLOCKED {head}")
    assert not comment_body_verdict_negative("VERDICT: MAYBE")
    assert not comment_body_verdict_negative(verdict_approve)
    for rows, allowed in (
        # Standalone carrier admits on its own.
        ([vreview(id=1, submitted_at=vstamp(1), body=verdict_approve)], True),
        # The observed clobber sequence now admits in either order.
        (
            [
                vreview(id=1, submitted_at=vstamp(1), body="SOURCE_REVIEW_READY"),
                vreview(id=2, submitted_at=vstamp(2), body=verdict_approve),
            ],
            True,
        ),
        (
            [
                vreview(id=1, submitted_at=vstamp(1), body=verdict_approve),
                vreview(id=2, submitted_at=vstamp(2), body="SOURCE_REVIEW_READY"),
            ],
            True,
        ),
        # The mirror carrier refuses, standalone and after a marker.
        ([vreview(id=1, submitted_at=vstamp(1), body=verdict_block)], False),
        (
            [
                vreview(id=1, submitted_at=vstamp(1), body="SOURCE_REVIEW_READY"),
                vreview(id=2, submitted_at=vstamp(2), body=verdict_block),
            ],
            False,
        ),
        (
            [
                vreview(id=1, submitted_at=vstamp(1), body="SOURCE_REVIEW_READY"),
                vreview(
                    id=2, submitted_at=vstamp(2), body=f"VERDICT: BLOCKED {head}"
                ),
            ],
            False,
        ),
        # A verdict from another trusted reviewer vetoes like any negative.
        (
            [
                vreview(id=1, submitted_at=vstamp(1), body="SOURCE_REVIEW_READY"),
                vreview(
                    id=2,
                    submitted_at=vstamp(2),
                    body=verdict_block,
                    user={"login": "other"},
                ),
            ],
            False,
        ),
        # Wrong-head carriers refuse: the SHA must equal this review's head.
        ([vreview(id=1, submitted_at=vstamp(1), body=f"VERDICT: APPROVE {other}")], False),
        (
            [
                review(
                    state="COMMENTED",
                    commit_id=other,
                    id=1,
                    submitted_at=vstamp(1),
                    body=verdict_approve,
                )
            ],
            False,
        ),
        # An untrusted verdict carries no authority in either direction.
        (
            [
                vreview(
                    id=1,
                    submitted_at=vstamp(1),
                    body=verdict_approve,
                    author_association="NONE",
                )
            ],
            False,
        ),
        (
            [
                vreview(id=1, submitted_at=vstamp(1), body="SOURCE_REVIEW_READY"),
                vreview(
                    id=2,
                    submitted_at=vstamp(2),
                    body=verdict_block,
                    user={"login": "other"},
                    author_association="NONE",
                ),
            ],
            True,
        ),
        # Other VERDICT prose stays neutral and attests nothing on its own.
        ([vreview(id=1, submitted_at=vstamp(1), body="VERDICT: MAYBE")], False),
        ([vreview(id=1, submitted_at=vstamp(1), body=f"VERDICT: APPROVE {head[:12]}")], False),
        # A carrier contradicted later in its own body attests nothing.
        (
            [vreview(id=1, submitted_at=vstamp(1), body=f"{verdict_approve}\nREPAIR_REQUIRED")],
            False,
        ),
        # A carrier body naming a positive marker later still attests: the
        # marker screening must not veto the verdict carrier in its own body.
        (
            [vreview(id=1, submitted_at=vstamp(1), body=f"{verdict_approve}\n\nSOURCE_REVIEW_READY")],
            True,
        ),
        (
            [
                vreview(
                    id=1,
                    submitted_at=vstamp(1),
                    body=f"{verdict_approve}\n\ndisposition: REVIEW_READY",
                )
            ],
            True,
        ),
        # A conditional verdict tail attests nothing on its own.
        (
            [vreview(id=1, submitted_at=vstamp(1), body=f"{verdict_approve} \u2014 pending security review")],
            False,
        ),
    ):
        assert reviews_allow_source_attestation(rows, head=head) is allowed, rows

    for bad_page in ('{"message": "Bad credentials"}', '[1]', '[{"a":1}] {"b":2}'):
        try:
            parse_paginated(bad_page)
        except ValueError:
            continue
        raise AssertionError(f"accepted malformed page {bad_page!r}")
    # A CHANGES_REQUESTED from a deleted account (user: null) must still block.
    assert not reviews_allow_source_attestation(
        [
            review(state="APPROVED", commit_id=head, id=1),
            review(state="CHANGES_REQUESTED", commit_id=head, id=2, user=None),
        ],
        head=head,
    )

    assert reviews_allow_source_attestation(
        [
            review(
                state="COMMENTED",
                commit_id=head,
                submitted_at="2026-10-15T01:00:01Z",
                body="SOURCE_REVIEW_READY",
            )
        ],
        head=head,
    )
    assert not reviews_allow_source_attestation(
        [
            review(
                state="COMMENTED",
                commit_id=head,
                submitted_at="2026-10-15T01:00:01Z",
                body="REVIEW_INCOMPLETE. This candidate is not SOURCE_REVIEW_READY; behavioral proof is missing.",
            )
        ],
        head=head,
    )
    assert not reviews_allow_source_attestation(
        [
            review(
                state="COMMENTED",
                commit_id=head,
                submitted_at="2026-10-15T01:00:02Z",
                body="SOURCE_REVIEW_READY",
            ),
            review(
                state="COMMENTED",
                commit_id=head,
                submitted_at="2026-10-15T01:00:03Z",
                body="No longer SOURCE_REVIEW_READY. REPAIR_REQUIRED.",
            ),
        ],
        head=head,
    )
    assert not reviews_allow_source_attestation(
        [
            review(
                state="COMMENTED",
                commit_id=other,
                submitted_at="2026-10-15T01:00:01Z",
                body="SOURCE_REVIEW_READY",
            )
        ],
        head=head,
    )
    assert not reviews_allow_source_attestation(
        [
            review(
                state="CHANGES_REQUESTED",
                commit_id=head,
                submitted_at="2026-10-15T01:00:01Z",
                body="",
            ),
            review(
                state="COMMENTED",
                commit_id=head,
                submitted_at="2026-10-15T01:00:02Z",
                body="SOURCE_REVIEW_READY",
            ),
        ],
        head=head,
    )

    # #14929: both carriers read residual lines the same way. A neutral residual
    # admits under either carrier; a retraction phrase refuses under either.
    verdict_open = f"VERDICT: APPROVE {head} — no blocking findings on this head."
    for residual, admits in (
        ("- Residual: the hosted lane on this head has not run.", True),
        ("Not checked by me. No cargo build or test run.", True),
        ("- The commit message still states the withdrawn attribution.", False),
        ("REPAIR_REQUIRED", False),
    ):
        marker_body = f"SOURCE_REVIEW_READY\n\n{residual}"
        verdict_body = f"{verdict_open}\n\n{residual}"
        assert comment_body_ready(marker_body) is admits, residual
        assert comment_body_verdict_ready(verdict_body, head) is admits, residual
        assert (body_refusal_reason(marker_body, head) is None) is admits, residual
        assert (body_refusal_reason(verdict_body, head) is None) is admits, residual
    reason = body_refusal_reason(
        f"{verdict_open}\n\n- The commit message still states the withdrawn attribution.",
        head,
    )
    assert reason is not None and "phrase 'withdrawn'" in reason, reason
    assert "later line of its own body" in reason, reason
    short = body_refusal_reason(f"VERDICT: APPROVE {head[:10]} — no blocking findings.", head)
    assert short is not None and "short SHA" in short and head in short, short
    # A refused carrier superseding an attesting review at the same head is named.
    superseded = [
        review(state="COMMENTED", commit_id=head, id=1,
               submitted_at="2026-10-15T01:00:01Z", body="SOURCE_REVIEW_READY"),
        review(state="COMMENTED", commit_id=head, id=2,
               submitted_at="2026-10-15T01:00:02Z",
               body=f"VERDICT: APPROVE {head[:10]} — no blocking findings."),
    ]
    assert not reviews_allow_source_attestation(superseded, head=head)
    details = refusal_details(superseded, head=head)
    assert len(details) == 1, details
    assert "short SHA" in details[0] and "supersedes" in details[0], details
    assert "2026-10-15T01:00:01Z" in details[0], details
    # A vetoing negative names its own refusing line.
    vetoed = [
        review(state="COMMENTED", commit_id=head, id=1,
               submitted_at="2026-10-15T01:00:01Z",
               body=f"{verdict_open}\n\n- The earlier timing claim is withdrawn."),
    ]
    assert not reviews_allow_source_attestation(vetoed, head=head)
    retracted = [
        review(state="COMMENTED", commit_id=head, id=1,
               submitted_at="2026-10-15T01:00:00Z", body="SOURCE_REVIEW_READY"),
        *vetoed,
    ]
    details = refusal_details(retracted, head=head)
    assert len(details) == 1 and "vetoes admission" in details[0], details
    assert "attesting review at 2026-10-15T01:00:00Z" in details[0], details
    details = refusal_details(vetoed, head=head)
    assert len(details) == 1 and "vetoes admission" in details[0], details
    assert "phrase 'withdrawn'" in details[0] and "timing claim" in details[0], details
    # No review at the head says so, counting reviews that target other commits.
    details = refusal_details(
        [review(state="COMMENTED", commit_id=other, body="SOURCE_REVIEW_READY")], head=head
    )
    assert details == [
        f"no trusted review on head {head} carries an attestation; "
        "1 trusted review(s) target other commits"
    ], details
    # An attesting set produces no details, and review text cannot inject a
    # workflow command or a line break into the log.
    assert refusal_details(
        [review(state="COMMENTED", commit_id=head, body="SOURCE_REVIEW_READY")], head=head
    ) == []
    assert _log_safe("a\n::error::x\r%0A") == "a : :error: :x %250A"
    assert _log_safe(":::") == ": : :" and "::" not in _log_safe("::::")
    # #14929: a Verdict column header row is not a disposition for either carrier.
    table = "\n\n| Verdict | Notes |\n|---|---|\n| x | y |"
    assert comment_body_ready("SOURCE_REVIEW_READY" + table)
    assert comment_body_verdict_ready(verdict_open + table, head)
    assert not comment_body_verdict_ready(
        verdict_open + "\n\n| Verdict | BLOCK |\n|---|---|\n| x | y |", head
    )
    # A veto from a later retraction line is explained by that line.
    # A refused VERDICT body is explained by its real refuser, not by a header row.
    reason = body_refusal_reason(
        verdict_open + "\n| Verdict | Notes |\n|---|---|\nThe build is red; tests fail.", head
    )
    assert reason is not None and "tests fail" in reason and "Notes |" not in reason, reason
    reason = negative_reason("Thanks\n\nThe earlier REVIEW_READY is withdrawn.", head)
    assert "earlier REVIEW_READY is withdrawn" in reason, reason
    # SHA shape messages.
    assert "uppercase" in (body_refusal_reason(f"VERDICT: APPROVE {head.upper()}", head) or "")
    assert "more hex digits" in (body_refusal_reason(f"VERDICT: APPROVE {head}a", head) or "")
    # An inert review at the head is counted rather than reported as no review.
    details = refusal_details(
        [review(state="COMMENTED", commit_id=head, body="")], head=head
    )
    assert len(details) == 1 and "1 trusted COMMENT review(s) on this head are empty" in details[0], details


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--self-test", action="store_true")
    # FileType returns the existing sys.stdin for '-', ignoring its encoding
    # argument. Read bytes so piped GitHub JSON also has an explicit UTF-8 boundary.
    parser.add_argument("--check-reviews", type=argparse.FileType("rb"))
    parser.add_argument(
        "--check-pull",
        type=argparse.FileType("rb"),
        help="pull request object (JSON) to read the Source review line from, with --check-reviews",
    )
    parser.add_argument("--repository", help="owner/name; read reviews with gh instead of a file")
    parser.add_argument("--pr", help="Pull request number for --repository")
    parser.add_argument("--head", help="Exact candidate head SHA")
    parser.add_argument("--author", help="PR author login (reserved for future custody checks)")
    parser.add_argument(
        "--commit-facts",
        type=argparse.FileType("rb"),
        help="offline commit parents and compare results (JSON) for the main-merge carry",
    )
    args = parser.parse_args()
    if args.self_test:
        self_test()
        return 0
    live = args.repository is not None and args.pr is not None
    if not args.head or (args.check_reviews is None and not live):
        parser.error(
            "--head plus --check-reviews or --repository/--pr are required unless --self-test is set"
        )
    if live:
        try:
            reviews = fetch_reviews(args.repository, args.pr)
        except (OSError, subprocess.SubprocessError, ValueError) as exc:
            print(
                f"::error::source review attestation refused: could not read reviews: {exc}",
                file=sys.stderr,
            )
            return 1
        try:
            pull = fetch_pull(args.repository, args.pr)
        except (OSError, subprocess.SubprocessError, ValueError) as exc:
            # The description is an optional carrier: without it only reviews count.
            print(
                f"::warning::could not read the pull request description ({exc}); "
                "only native reviews are considered for the source review attestation",
                file=sys.stderr,
            )
            pull = None
    else:
        try:
            reviews = parse_paginated(args.check_reviews.read().decode("utf-8"))
            pull = None
            if args.check_pull is not None:
                pull = json.loads(args.check_pull.read().decode("utf-8"))
                if not isinstance(pull, dict):
                    raise ValueError("pull request data is not an object")
        except ValueError as exc:
            print(
                f"::error::source review attestation refused: malformed review data: {exc}",
                file=sys.stderr,
            )
            return 1
    carry_notes: list[str] = []
    selected: list[dict[str, Any]] = []
    if not reviews_allow_source_attestation(
        reviews, head=args.head, author=args.author, pull=pull, selected=selected
    ):
        facts: CommitFacts | None = None
        try:
            if args.commit_facts is not None:
                data = json.loads(args.commit_facts.read().decode("utf-8"))
                if not isinstance(data, dict):
                    raise ValueError("commit facts are not an object")
                facts = CommitFacts(data)
            elif live and isinstance(pull, dict):
                base = pull.get("base")
                base_ref = str(base.get("ref") or "") if isinstance(base, dict) else ""
                if base_ref:
                    facts = LiveCommitFacts(args.repository, base_ref)
        except ValueError as exc:
            carry_notes.append(f"commit facts are malformed ({exc})")
        if facts is not None:
            carried, carry_notes = carried_attestation(
                reviews, head=args.head, facts=facts, selected=selected
            )
            if carried is not None:
                print(
                    f"::notice::source review attestation for {_log_safe(carried)} "
                    f"carried to {_log_safe(args.head)} across base merges that leave "
                    f"the PR's change unchanged, from {_attestation_source(selected)}",
                    file=sys.stderr,
                )
                return 0
        print(
            "::error::source review attestation refused: a trusted reviewer "
            "(OWNER/MEMBER/COLLABORATOR) must post a current-head COMMENT whose first line is "
            "exactly SOURCE_REVIEW_READY or REVIEW_READY (or disposition: of either) with no "
            "contradicting disposition text, a COMMENT whose first line is "
            f"`VERDICT: APPROVE {args.head}`, or a native APPROVED on the head; narrative "
            "tokens and quoted examples do not count (#8157). When GitHub throttles review "
            "writes, a same-repository pull request may instead carry one description line "
            f"`Source review: REVIEW_READY {args.head}` with the full current head SHA (#4984)",
            file=sys.stderr,
        )
        # #14929: name the evidence that refused, so a carrier refused by its own
        # later line, or a later body that superseded an attesting review at an
        # unchanged head, does not read as "no review at this head".
        # Diagnostic only: a malformed review field must not turn the clean
        # refusal into a traceback, and review data is untrusted log text.
        try:
            details = refusal_details(reviews, head=args.head, pull=pull)
        except _InvalidReviewId as exc:
            details = [str(exc)]
        except Exception as exc:  # diagnostics never change the exit code
            details = [f"the refusal could not be explained ({type(exc).__name__})"]
        for detail in details + [f"main-merge carry: {note}" for note in carry_notes]:
            print(
                f"::error::source review refusal detail: {_log_safe(detail)}",
                file=sys.stderr,
            )
        return 1
    print(
        f"::notice::source review attestation for {_log_safe(args.head)} "
        f"from {_attestation_source(selected)}",
        file=sys.stderr,
    )
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except _InvalidReviewId as exc:
        print(
            f"::error::source review attestation refused: {exc}",
            file=sys.stderr,
        )
        raise SystemExit(1)
