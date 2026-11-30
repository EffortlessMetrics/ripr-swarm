"""Bind a validated history sync to its live authorization and integration.

Read-only companion to candidate_admission.history_sync_check. Its digest is
an invocation-local continuity witness, not product proof or an atomic base
lease. It never admits a different head, publishes a check, or merges a PR.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import subprocess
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
             source: str, destination_base: str, *, request_kind: str = 'pull_request',
             request: dict[str, Any] | None = None) -> dict[str, Any]:
    """Re-run the canonical validator and bind the actual current GitHub G."""
    require(repository in REPOSITORIES and type(number) is int and number > 0,
            'invalid repository or PR identity')
    require(request_kind in ('pull_request', 'history-sync'), 'unknown history request kind')
    require(all(isinstance(s, str) and OID.fullmatch(s)
                for s in (head, base, destination_base)), 'invalid exact commit identity')
    root = f'repos/{repository}'
    pr_path, base_path = f'{root}/pulls/{number}', f'{root}/git/ref/heads/main'
    current = api(pr_path)
    if request_kind == 'history-sync':
        from candidate_admission import history_sync_dispatch_matches
        require(isinstance(current, dict)
                and history_sync_dispatch_matches(current, repository, request),
                'full-history dispatch no longer binds the native request')
        if integration == '':
            integration = current.get('merge_commit_sha')
    require(isinstance(integration, str) and OID.fullmatch(integration), 'invalid exact commit identity')

    def identity(pr: Any) -> bool:
        if not isinstance(pr, dict):
            return False
        h, b = pr.get('head') or {}, pr.get('base') or {}
        labels = pr.get('labels')
        return (pr.get('number') == number and pr.get('state') == 'open'
                and pr.get('draft') is False and h.get('sha') == head
                and (h.get('repo') or {}).get('full_name') == repository
                and b.get('sha') == base and b.get('ref') == 'main'
                and (b.get('repo') or {}).get('full_name') == repository
                and pr.get('merge_commit_sha') == integration
                and (request_kind != 'history-sync'
                     or (history_sync_dispatch_matches(pr, repository, request)
                         and pr.get('node_id') == current.get('node_id')))
                and isinstance(labels, list)
                and {'history-sync', 'merge-ready'} <= {
                    label.get('name') for label in labels if isinstance(label, dict)})

    require(identity(current), 'live PR no longer binds the admitted H/B/G')
    ref = api(base_path)
    require(isinstance(ref, dict) and (ref.get('object') or {}).get('sha') == base,
            'destination main moved')
    captured: dict[str, Any] = {}

    def recorded(path: str, **kwargs: Any) -> Any:
        result = api(path, **kwargs)
        captured[path] = result
        return result

    if request_kind == 'history-sync':
        verdict = validator(current, repository, 'workflow_dispatch', base, recorded, request=request)
    else:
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
    if request_kind == 'history-sync':
        native_ref = api(f'{root}/git/ref/pull/{number}/merge')
        require(isinstance(native_ref, dict) and native_ref.get('ref') == f'refs/pull/{number}/merge'
                and (native_ref.get('object') or {}).get('type') == 'commit'
                and (native_ref.get('object') or {}).get('sha') == integration,
                'native PR merge ref differs from the admitted integration')
    # Reduce the acquisition window. This is readback, not a compare-and-swap
    # lease: protected expected-base enforcement remains independently required.
    reread = api(pr_path)
    ref_after = api(base_path)
    require(identity(reread) and reread.get('body') == current.get('body')
            and isinstance(ref_after, dict)
            and (ref_after.get('object') or {}).get('sha') == base,
            'subject moved while reading its continuity witness')
    witness = dict(schema='ripr.history_sync_live.v1', repository=repository, pr=number,
                   head=head, base=base, integration=integration, tree=tree,
                   source=source, destination_base=destination_base,
                   label_event=event['id'], label_created_at=event['created_at'],
                   label_actor=actor, role=permission['role_name'])
    if request_kind == 'history-sync':
        witness.update(request_kind=request_kind, request_ref=request['request_ref'],
                       repository_id=request['repository_id'], pr_id=current['node_id'],
                       workflow_generation=request['workflow_generation'])
    return witness


def canonical(value: Any) -> str:
    return json.dumps(value, sort_keys=True, separators=(',', ':'), ensure_ascii=False)


def qualification_subject(witness: dict[str, Any]) -> dict[str, Any]:
    require(witness.get('request_kind') == 'history-sync', 'explicit history subject is unavailable')
    return dict(version=2, repository=witness['repository'], repository_id=witness['repository_id'],
                pr_id=witness['pr_id'], pr_number=witness['pr'],
                destination_repository_id=witness['repository_id'], destination_ref='refs/heads/main',
                head=witness['head'], base=witness['base'], merge=witness['integration'], tree=witness['tree'],
                parents=[witness['base'], witness['head']], workflow_generation=witness['workflow_generation'],
                request_kind=witness['request_kind'], request_ref=witness['request_ref'])


def git_read(*args: str) -> str:
    try:
        done = subprocess.run(['git', *args], capture_output=True, check=False, timeout=30)
    except subprocess.TimeoutExpired as error:
        raise Refused('qualified subject Git read timed out') from error
    require(done.returncode == 0, 'qualified subject Git read failed')
    return done.stdout.decode('utf-8').strip()


def verify_subject(environ: Any = None, read_git: Callable[..., str] = git_read) -> dict[str, Any]:
    """Bind an explicit consumer before any build without forging native metadata."""
    from candidate_admission import history_sync_native_request
    env = os.environ if environ is None else environ
    request = history_sync_native_request(env)
    require(request is not None, 'qualified history subject requires the real native full-history request')
    raw, identity = env.get('RIPR_QUALIFICATION_SUBJECT_JSON', ''), env.get('RIPR_QUALIFICATION_SUBJECT_IDENTITY', '')
    require(bool(raw) and isinstance(identity, str) and DIGEST.fullmatch(identity),
            'qualified history subject or identity is missing')
    subject = json.loads(raw)
    require(isinstance(subject, dict) and raw == canonical(subject), 'qualified subject is not canonical JSON')
    require(hashlib.sha256(raw.encode('utf-8')).hexdigest() == identity, 'qualified subject digest differs')
    expected_fields = {'version', 'repository', 'repository_id', 'pr_id', 'pr_number',
                       'destination_repository_id', 'destination_ref', 'head', 'base', 'merge',
                       'tree', 'parents', 'workflow_generation', 'request_kind', 'request_ref'}
    require(set(subject) == expected_fields and type(subject['version']) is int and subject['version'] == 2,
            'qualified subject schema is unknown or incomplete')
    require(all(subject.get(key) == value and type(subject.get(key)) is type(value)
                for key, value in request.items()), 'qualified subject differs from native request')
    require(subject['destination_repository_id'] == request['repository_id']
            and subject['destination_ref'] == 'refs/heads/main'
            and isinstance(subject['pr_id'], str) and bool(subject['pr_id']), 'qualified destination or PR identity is invalid')
    require(all(isinstance(subject[key], str) and OID.fullmatch(subject[key]) for key in ('base', 'merge', 'tree'))
            and subject['parents'] == [subject['base'], subject['head']], 'qualified integration identity is invalid')
    require(read_git('rev-parse', 'HEAD^{commit}') == subject['merge']
            and read_git('rev-parse', 'HEAD^{tree}') == subject['tree']
            and read_git('show', '-s', '--format=%P', 'HEAD').split() == subject['parents'],
            'consumer checkout differs from admitted P/tree/[B,H]')
    return subject


def fingerprint(witness: dict[str, Any]) -> str:
    return hashlib.sha256(json.dumps(witness, sort_keys=True,
                                     separators=(',', ':')).encode()).hexdigest()


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(description=__doc__)
    for name in ('repository', 'head', 'base', 'integration', 'source', 'destination-base'):
        p.add_argument('--' + name)
    p.add_argument('--pr', type=int)
    p.add_argument('--expect-digest')
    p.add_argument('--request-kind', choices=('pull_request', 'history-sync'), default='pull_request')
    p.add_argument('--verify-subject', action='store_true')
    args = p.parse_args(argv)
    try:
        if args.verify_subject:
            subject = verify_subject()
            print(f"Verified explicit history subject {subject['merge']} tree {subject['tree']}")
            return 0
        if any(getattr(args, name) is None for name in
               ('repository', 'head', 'base', 'integration', 'source', 'destination_base', 'pr')):
            p.error('snapshot requires repository, PR, H, B, integration, source and destination base')
        # Imported from the same pinned trusted bundle as this helper. The
        # existing validator remains the sole source/ancestry admission policy.
        from candidate_admission import gh_api_json, history_sync_check, history_sync_native_request
        witness = snapshot(gh_api_json, history_sync_check,
                           args.repository, args.pr, args.head, args.base,
                           args.integration, args.source, args.destination_base,
                           request_kind=args.request_kind, request=history_sync_native_request())
        observed = fingerprint(witness)
        if args.expect_digest is not None:
            require(bool(DIGEST.fullmatch(args.expect_digest))
                    and observed == args.expect_digest,
                    'authorization or composition changed after admission')
        if args.request_kind == 'history-sync':
            subject = qualification_subject(witness)
            raw = canonical(subject)
            if args.expect_digest is not None:
                require(os.environ.get('RIPR_QUALIFICATION_SUBJECT_JSON') == raw
                        and os.environ.get('RIPR_QUALIFICATION_SUBJECT_IDENTITY') == hashlib.sha256(raw.encode('utf-8')).hexdigest(),
                        'frozen qualification subject differs from final live witness')
            print(f'subject_json={raw}')
            print(f'subject_identity={hashlib.sha256(raw.encode("utf-8")).hexdigest()}')
            print(f'subject_sha={subject["merge"]}')
            print(f'subject_tree={subject["tree"]}')
            print(f'subject_base={subject["base"]}')
            print(f'pr_id={subject["pr_id"]}')
        print(f'digest={observed}')
        return 0
    except (Refused, OSError, ValueError, TypeError, KeyError, AttributeError) as error:
        print(f'history-sync continuity refused: {error}', file=sys.stderr)
        return 1


if __name__ == '__main__':
    raise SystemExit(main())
