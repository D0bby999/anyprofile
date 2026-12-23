import contextlib
import io
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch

HERE = Path(__file__).resolve().parent
BUILDER = HERE.parents[1] / 'aosp-kit' / 'build-lite.sh'


class LiteTools(unittest.TestCase):
    @unittest.skipUnless(sys.platform == 'darwin', 'macOS sampler')
    def test_unstable_process_set_invalidates_run(self):
        main = runpy.run_path(str(HERE / 'measure-footprint.py'))['main']
        sample = dict(started=10, phys_footprint_bytes=1048576, rss_bytes=1048576, cpu_seconds=1)
        for samples in ([None], [sample, None], [sample, dict(sample, started=11)]):
            with self.subTest(samples=samples), contextlib.ExitStack() as stack:
                stack.enter_context(patch.object(sys, 'argv', ['sample', '--duration', '2', '--pids', '123']))
                stack.enter_context(patch.dict(main.__globals__, sample_pid=Mock(side_effect=samples), host_vm_stats=lambda: (0, 0)))
                stack.enter_context(patch('time.sleep'))
                stack.enter_context(contextlib.redirect_stderr(io.StringIO()))
                with self.assertRaises(SystemExit) as err:
                    main()
                self.assertEqual(err.exception.code, 2)

    def test_export_is_complete_and_never_reused(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            artifacts = root / 'artifacts'
            artifacts.mkdir()
            (artifacts / 'manifest.pinned.xml').write_text('<manifest/>')
            (artifacts / 'manifest.pinned.xml.sha256').write_text('testhash')
            build = root / 'src/build'
            build.mkdir(parents=True)
            (build / 'envsetup.sh').write_text('''
lunch() { :; }
m() {
    local dir="$OUT_DIR/target/product/vsoc_arm64_only"
    mkdir -p "$dir/system" "$dir/vendor"
    for file in boot init_boot vendor_boot super vbmeta userdata; do echo image > "$dir/$file.img"; done
    echo system > "$dir/system/build.prop"
    echo vendor > "$dir/vendor/build.prop"
    if [[ $BROKEN == yes ]]; then rm "$dir/vbmeta.img"; fi
}
''')

            def export(variant, broken='no'):
                env = dict(os.environ, WORK_DIR=tmp, OUT_ARCHIVE_DIR=str(artifacts), BROKEN=broken)
                return subprocess.run(['bash', '-c', 'source "$1"; build_variant "$2" mock', 'test', str(BUILDER), variant],
                                      env=env, capture_output=True, text=True)

            result = export('B0')
            self.assertEqual(result.returncode, 0, result.stderr)
            dest = artifacts / 'B0'
            for name in ('system', 'vendor'):
                self.assertEqual((dest / name / 'build.prop').read_text().strip(), name)
            self.assertNotEqual(export('B0').returncode, 0)
            self.assertNotEqual(export('D', 'yes').returncode, 0)
            self.assertFalse((artifacts / 'D').exists())
            self.assertFalse(list(artifacts.glob('.D.*')))


if __name__ == '__main__':
    unittest.main()
