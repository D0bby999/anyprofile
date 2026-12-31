# SPDX-License-Identifier: AGPL-3.0-or-later
import json
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import notarize

ROOT = Path(__file__).resolve().parents[1]
ID = '195bd41d-9ce1-44f4-93ef-350b9de6c331'
TIMEOUT = subprocess.CompletedProcess([], 1, '', 'NSURLErrorDomain Code=-1001 "The request timed out."')


def reply(**data):
    return subprocess.CompletedProcess([], 0, json.dumps(data), '')


@patch('notarize.time.sleep')
@patch('notarize.subprocess.run')
class NotaryTest(unittest.TestCase):
    def test_timeout_reconciles_exact_upload_without_resubmitting(self, run, sleep):
        run.side_effect = [TIMEOUT, reply(history=[{'name': 'old.zip', 'id': 'other'},
                                                    {'name': 'unique.zip', 'id': ID}]),
                           TIMEOUT, reply(id=ID, status='In Progress'), reply(id=ID, status='Accepted')]
        notarize.submit(Path('unique.zip'), [])
        self.assertEqual([c.args[0][2] for c in run.call_args_list],
                         ['submit', 'history', 'info', 'info', 'info'])

    def test_missing_receipt_does_not_replay(self, run, sleep):
        run.side_effect = [TIMEOUT] + [reply(history=[])] * 3
        with self.assertRaises(SystemExit):
            notarize.submit(Path('unique.zip'), [])
        self.assertEqual(sum(c.args[0][2] == 'submit' for c in run.call_args_list), 1)

    def test_ambiguous_receipt_stops_before_polling(self, run, sleep):
        run.side_effect = [TIMEOUT, reply(history=[{'name': 'same.zip', 'id': ID},
                                                   {'name': 'same.zip', 'id': 'other'}])]
        with self.assertRaises(SystemExit):
            notarize.submit(Path('same.zip'), [])
        self.assertEqual([c.args[0][2] for c in run.call_args_list], ['submit', 'history'])

    def test_unique_upload_keeps_original_even_on_failure(self, run, sleep):
        with tempfile.TemporaryDirectory() as tmp:
            artifact = Path(tmp) / 'app.dmg'
            artifact.write_bytes(b'signed')
            run.side_effect = [reply(id=ID), reply(id=ID, status='Accepted'), TIMEOUT,
                               reply(history=[]), reply(history=[]), reply(history=[])]
            notarize.main(artifact, [])
            with self.assertRaises(SystemExit):
                notarize.main(artifact, [])
            uploads = [Path(c.args[0][3]) for c in run.call_args_list if c.args[0][2] == 'submit']
            self.assertEqual(len(set(uploads)), 2)
            self.assertTrue(all(p != artifact and p.suffix == '.dmg' for p in uploads))
            self.assertEqual(list(artifact.parent.iterdir()), [artifact])
            self.assertEqual(artifact.read_bytes(), b'signed')

    def test_fail_closed(self, run, sleep):
        for result in [reply(id=ID, status='Invalid'), reply(status='Accepted'),
                       reply(id='different', status='Accepted'), subprocess.CompletedProcess([], 1, '', 'HTTP 401')]:
            run.side_effect = [reply(id=ID), result]
            with self.assertRaises(SystemExit):
                notarize.submit(Path('unique.dmg'), [])


class InstallerTest(unittest.TestCase):
    def test_only_current_nsis(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            config = root / 'apps/desktop/src-tauri/tauri.conf.json'
            config.parent.mkdir(parents=True)
            config.write_text('{"version":"2.2.1"}')
            folder = root / 'release/bundle/nsis'
            folder.mkdir(parents=True)
            (folder / 'AnyProfile_2.1.0_x64-setup.exe').write_bytes(b'old')
            cmd = ['bash', ROOT / 'scripts/stage-nsis.sh', 'release']
            self.assertNotEqual(subprocess.run(cmd, cwd=root, capture_output=True).returncode, 0)
            (folder / 'AnyProfile_2.2.1_x64-setup.exe').write_bytes(b'current')
            subprocess.run(cmd, cwd=root, check=True)
            self.assertEqual((root / 'build/bin/AnyProfile-amd64-installer.exe').read_bytes(), b'current')


if __name__ == '__main__':
    unittest.main()
