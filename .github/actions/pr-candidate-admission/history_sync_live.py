"""Bind a validated history sync to its live authorization and integration.

Read-only companion to candidate_admission.history_sync_check. Its digest is
an invocation-local continuity witness, not product proof or an atomic base
lease. It never admits a different head, publishes a check, or merges a PR.

The admitted base B is the first parent of the tested merge G. GitHub builds G
on the main it sees at that moment but keeps recording the PR base of the last
push, so the recorded base may be B or an ancestor of B, never a commit B lacks.
Live main may
advance while the hosted run is in flight, so B must be live main or one of its
ancestors, not necessarily its tip. A main that no longer contains B refuses.
GitHub also recomposes the live PR's merge commit once main moves cleanly. That
recomposition is accepted only when it merges the same head H onto a main commit
that descends from B; the tested G stays the witnessed subject.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys
from typing import Any, Callable
from urllib.parse import quote

OID = re.compile(r'[0-9a-f]{40}')
DIGEST = re.compile(r'[0-9a-f]{64}')
REPOSITORIES = {'EffortlessMetrics/ripr', 'EffortlessMetrics/ripr-swarm'}


class Refused(ValueError):
    pass


def require(condition: bool, message: str) -> None:
    if not condition:
        raise Refused(message)


def snapshot(api: Callable[..., Any], validator: Callable[..., dict[str, str]],
             repository: str, number: int, head: str, base: str, integration: str,
             source: str, destination_base: str) -> dict[str, Any]:
    """Re-run the canonical validator and bind the actual current GitHub G."""
    require(repository in REPOSITORIES and type(number) is int and number > 0,
            'invalid repository or PR identity')
    require(all(isinstance(s, str) and OID.fullmatch(s)
                for s in (head, base, integration, destination_base)), 'invalid exact commit identity')
    root = f'repos/{repository}'
    pr_path, base_path = f'{root}/pulls/{number}', f'{root}/git/ref/heads/main'
    current = api(pr_path)

    def identity(pr: Any) -> bool:
        if not isinstance(pr, dict):
            return False
        h, b = pr.get('head') or {}, pr.get('base') or {}
        labels = pr.get('labels')
        return (pr.get('number') == number and pr.get('state') == 'open'
                and pr.get('draft') is False and h.get('sha') == head
                and (h.get('repo') or {}).get('full_name') == repository
                and b.get('ref') == 'main'
                and (b.get('repo') or {}).get('full_name') == repository
                and isinstance(labels, list)
                and {'history-sync', 'merge-ready'} <= {
                    label.get('name') for label in labels if isinstance(label, dict)})

    require(identity(current), 'live PR no longer binds the admitted H')

    def descends(tip: Any, ancestor: str) -> bool:
        """Whether tip is ancestor or a descendant of it. Unread refuses."""
        if not (isinstance(tip, str) and OID.fullmatch(tip)):
            return False
        if tip == ancestor:
            return True
        compared = api(f'{root}/compare/{ancestor}...{tip}?per_page=1')
        return (isinstance(compared, dict) and compared.get('status') == 'ahead'
                and (compared.get('base_commit') or {}).get('sha') == ancestor
                and (compared.get('merge_base_commit') or {}).get('sha') == ancestor)

    def records_base(pr: Any) -> bool:
        """The PR's recorded base is B, or older main that B contains."""
        recorded = (pr.get('base') or {}).get('sha')
        return (isinstance(recorded, str) and bool(OID.fullmatch(recorded))
                and descends(base, recorded))

    require(records_base(current), 'recorded PR base is not contained in the admitted base')

    def tip_of(ref: Any) -> Any:
        return (ref.get('object') or {}).get('sha') if isinstance(ref, dict) else None

    def contains_base(ref: Any) -> bool:
        return descends(tip_of(ref), base)

    def binds_integration(pr: Any) -> bool:
        """G itself, or GitHub's recomposition of H onto a later main."""
        live = pr.get('merge_commit_sha')
        if live == integration:
            return True
        if not (isinstance(live, str) and OID.fullmatch(live)):
            return False
        merge = api(f'{root}/git/commits/{live}')
        parents = merge.get('parents') if isinstance(merge, dict) else None
        if not (isinstance(parents, list) and len(parents) == 2
                and merge.get('sha') == live
                and all(isinstance(p, dict) for p in parents)
                and parents[1].get('sha') == head):
            return False
        onto = parents[0].get('sha')
        return (descends(onto, base)
                and descends(tip_of(api(base_path)), onto))

    require(binds_integration(current), 'live merge commit is not H on a main that contains B')

    # Main landing other work during the run keeps G = [B,H] intact; only a
    # main that dropped B (rewritten, diverged, behind or unreadable) refuses.
    require(contains_base(api(base_path)), 'admitted base is not an ancestor of live main')
    captured: dict[str, Any] = {}

    def recorded(path: str, **kwargs: Any) -> Any:
        result = api(path, **kwargs)
        captured[path] = result
        return result

    verdict = validator(current, repository, 'pull_request', base, recorded)
    require(isinstance(verdict, dict) and verdict.get('status') == 'validated',
            'canonical history-sync admission no longer validates')
    require(f"{verdict.get('source')}@{verdict.get('source_sha')}" == source
            and verdict.get('destination_base') == destination_base,
            'source declaration changed')
    # Bind the particular event which the canonical validator authorized, not
    # merely label presence. Any removal/reapplication changes this identity.
    events = captured.get(f'{root}/issues/{number}/events?per_page=100')
    require(isinstance(events, list), 'authorized label event was not observed')
    toggles = [e for e in events if isinstance(e, dict)
               and e.get('event') in ('labeled', 'unlabeled')
               and (e.get('label') or {}).get('name') == 'history-sync']
    require(bool(toggles) and all(isinstance(e.get('created_at'), str)
                                 and type(e.get('id')) is int and e['id'] > 0
                                 for e in toggles), 'authorized label event identity is invalid')
    event = max(toggles, key=lambda e: (e['created_at'], e['id']))
    actor = (event.get('actor') or {}).get('login')
    require(event.get('event') == 'labeled' and isinstance(actor, str) and bool(actor),
            'history-sync authorization was withdrawn')
    permission = captured.get(f'{root}/collaborators/{quote(actor)}/permission')
    require(isinstance(permission, dict) and permission.get('role_name') in ('admin', 'maintain'),
            'authorizing actor no longer has the required role')
    commit = api(f'{root}/git/commits/{integration}')
    require(isinstance(commit, dict) and commit.get('sha') == integration
            and isinstance(commit.get('parents'), list)
            and [p.get('sha') for p in commit['parents'] if isinstance(p, dict)] == [base, head]
            and len(commit['parents']) == 2, 'integration parents differ from [B,H]')
    tree = (commit.get('tree') or {}).get('sha')
    require(isinstance(tree, str) and bool(OID.fullmatch(tree)), 'integration tree is unavailable')
    # Reduce the acquisition window. This is readback, not a compare-and-swap
    # lease: protected expected-base enforcement remains independently required.
    reread = api(pr_path)
    require(identity(reread) and records_base(reread) and binds_integration(reread)
            and reread.get('body') == current.get('body')
            and contains_base(api(base_path)),
            'subject moved while reading its continuity witness')
    return dict(schema='ripr.history_sync_live.v1', repository=repository, pr=number,
                head=head, base=base, integration=integration, tree=tree,
                source=source, destination_base=destination_base,
                label_event=event['id'], label_created_at=event['created_at'],
                label_actor=actor, role=permission['role_name'])


def fingerprint(witness: dict[str, Any]) -> str:
    return hashlib.sha256(json.dumps(witness, sort_keys=True,
                                     separators=(',', ':')).encode()).hexdigest()


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(description=__doc__)
    for name in ('repository', 'head', 'base', 'integration', 'source', 'destination-base'):
        p.add_argument('--' + name, required=True)
    p.add_argument('--pr', required=True, type=int)
    p.add_argument('--expect-digest')
    args = p.parse_args(argv)
    try:
        # Imported from the same pinned trusted bundle as this helper. The
        # existing validator remains the sole source/ancestry admission policy.
        from candidate_admission import gh_api_json, history_sync_check
        observed = fingerprint(snapshot(gh_api_json, history_sync_check,
                                        args.repository, args.pr, args.head, args.base,
                                        args.integration, args.source, args.destination_base))
        if args.expect_digest is not None:
            require(bool(DIGEST.fullmatch(args.expect_digest))
                    and observed == args.expect_digest,
                    'authorization or composition changed after admission')
        print(f'digest={observed}')
        return 0
    except (Refused, OSError, ValueError, TypeError, KeyError, AttributeError) as error:
        print(f'history-sync continuity refused: {error}', file=sys.stderr)
        return 1


if __name__ == '__main__':
    raise SystemExit(main())
