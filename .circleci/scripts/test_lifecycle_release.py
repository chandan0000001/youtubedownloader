"""Lifecycle routing, PE failure bounds, icon sizes and documentation contracts."""
from pathlib import Path
import struct
import tempfile
import unittest
import route_pipeline
from verify_windows_resources import inspect_resources
from check_markdown_links import check_file
ROOT=Path(__file__).resolve().parents[2]
class LifecycleReleaseTests(unittest.TestCase):
    def test_lifecycle_and_branding_changes_require_windows_validation(self):
        for file in ['crates/protube/src/lifecycle/mod.rs','crates/protube/src/lifecycle/windows.rs','crates/protube/resources/protube.ico','crates/protube/build.rs','crates/protube/tests/lifecycle_tests.rs','crates/protube/tests/restart_server_tests.rs','Cargo.toml','Cargo.lock','crates/protube/Cargo.toml']:
            flags,_=route_pipeline.compute_routing('feature/unified-application-lifecycle','','abc',False,False,[file])
            self.assertTrue(flags['run_windows_compat'],file)
    def test_docs_and_website_stay_outside_application_build(self):
        for branch in ['main','feature/unified-application-lifecycle']:
            for paths in [['website/src/docs-content.ts'],['docs/INSTAGRAM_AUTHENTICATION.md'],['README.md','website/public/favicon.ico']]:
                flags,_=route_pipeline.compute_routing(branch,'','abc',False,False,paths)
                self.assertTrue(flags['run_docs_only'])
    def test_explicit_validation_never_selects_publishing(self):
        flags,_=route_pipeline.compute_routing('feature/unified-application-lifecycle','','abc',True,False,['crates/protube/src/lifecycle/mod.rs'])
        self.assertTrue(flags['run_validate_only']);self.assertFalse(flags['run_ci_and_release']);self.assertFalse(flags['run_tag_promote'])
    def test_windows_icon_contains_every_requested_size(self):
        data=(ROOT/'crates/protube/resources/protube.ico').read_bytes();reserved,kind,count=struct.unpack_from('<HHH',data)
        self.assertEqual((reserved,kind),(0,1));sizes={data[6+i*16] or 256 for i in range(count)}
        self.assertEqual(sizes,{16,24,32,48,64,128,256})
    def test_truncated_or_non_pe_payloads_fail_closed(self):
        with tempfile.TemporaryDirectory() as d:
            p=Path(d)/'fixture.exe'
            for payload in [b'',b'not an executable',b'MZ'+b'\x00'*126]:
                p.write_bytes(payload)
                with self.assertRaises((ValueError,struct.error,IndexError)):
                    inspect_resources(p,'0.1.7')
    def test_local_markdown_links_detect_missing_and_escaping_paths(self):
        with tempfile.TemporaryDirectory() as d:
            root=Path(d);p=root/'README.md';(root/'ok.md').write_text('fine');p.write_text('[good](ok.md) [bad](missing.md) [escape](../elsewhere)')
            errors=check_file(p,root);self.assertEqual(len(errors),2)
    def test_historical_notes_are_not_relabelled(self):
        for version in ['0.1.2','0.1.3','0.1.4','0.1.5','0.1.6']:
            text=(ROOT/'docs'/f'RELEASE_NOTES_v{version}.md').read_text()
            self.assertIn('v'+version,text.splitlines()[0]);self.assertNotIn('v0.1.7',text.splitlines()[0])
if __name__=='__main__':unittest.main()
