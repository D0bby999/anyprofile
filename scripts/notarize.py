# SPDX-License-Identifier: AGPL-3.0-or-later
import json
import os
import subprocess
import sys
import time
from pathlib import Path
from uuid import UUID, uuid4


def notary(auth, command, *args, timeout=60):
    try:
        result = subprocess.run(['xcrun', 'notarytool', command, *args, *auth, '--output-format', 'json'],
                                capture_output=True, text=True, timeout=timeout)
    except subprocess.TimeoutExpired:
        return None
    if result.returncode:
        if 'Code=-1001' in result.stderr or 'timed out' in result.stderr.lower():
            return None
        raise SystemExit(f'notarytool {command} failed (exit {result.returncode})')
    try:
        data = json.loads(result.stdout)
    except ValueError:
        raise SystemExit(f'Invalid JSON from notarytool {command}') from None
    if not isinstance(data, dict):
        raise SystemExit(f'Invalid response from notarytool {command}')
    return data


def recover(name, auth):
    for delay in (0, 10, 20):
        time.sleep(delay)
        result = notary(auth, 'history')
        if result is None:
            continue
        history = result.get('history')
        if not isinstance(history, list) or not all(isinstance(row, dict) for row in history):
            raise SystemExit('Invalid notarytool history')
        matches = [row for row in history if row.get('name') == name]
        if len(matches) == 1:
            return matches[0]
        if matches:
            break
    raise SystemExit(f'Cannot identify a unique receipt for {name}; inspect history before retrying')


def submit(path, auth):
    receipt = notary(auth, 'submit', str(path), '--no-wait', timeout=1800)
    if receipt is None:
        receipt = recover(path.name, auth)
    submission = receipt.get('id')
    try:
        if not isinstance(submission, str) or str(UUID(submission)) != submission.lower():
            raise ValueError
    except ValueError:
        raise SystemExit('Invalid notarization receipt') from None
    print(f'Checking notarization {submission} for {path.name}', flush=True)
    deadline = time.monotonic() + 1800
    while time.monotonic() < deadline:
        info = notary(auth, 'info', submission, timeout=min(60, max(1, deadline - time.monotonic())))
        if info is not None:
            if info.get('id') != submission:
                raise SystemExit('Notarization ID mismatch')
            if info.get('status') == 'Accepted':
                return
            if info.get('status') != 'In Progress':
                raise SystemExit(f'Notarization not accepted; check notarytool log {submission}')
        time.sleep(15)
    raise SystemExit(f'Timed out waiting for notarization {submission}')


def main(path, auth):
    # A unique upload name distinguishes this attempt from earlier builds in Apple history.
    upload = path.with_name(f'{path.stem}-{uuid4().hex}{path.suffix}')
    os.link(path, upload)
    try:
        submit(upload, auth)
    finally:
        upload.unlink()


if __name__ == '__main__':
    main(Path(sys.argv[1]), sys.argv[2:])
