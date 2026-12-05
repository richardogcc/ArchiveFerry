"""Black-box preservation and recovery checks. Only generated inputs in a private tempdir."""
import hashlib
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import tarfile
import tempfile
import unittest
import warnings
import zipfile

CLI = Path(os.environ.get("ARCHIVEFERRY_BIN", "target/debug/archiveferry")).resolve()


def run(*args, ok=True):
    p = subprocess.run([CLI, *map(str, args)], capture_output=True, text=True)
    if (p.returncode == 0) != ok:
        raise AssertionError(f"{args}: exit {p.returncode}\n{p.stdout}\n{p.stderr}")
    return p.stdout


def pack_zip(path, entries):
    with warnings.catch_warnings(), zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as z:
        warnings.simplefilter("ignore", UserWarning)
        for name, data in entries:
            z.writestr(name, data)


def pack_tar(path, entries):
    with tarfile.open(path, "w:gz") as t:
        for name, data in entries:
            h = tarfile.TarInfo(name)
            h.size = len(data)
            t.addfile(h, io.BytesIO(data))


class Migration(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.dest = self.root / "destination"
        self.src = self.root / "parts"
        self.job = self.root / "job"
        self.dest.mkdir()
        self.src.mkdir()

    def plan(self, *inputs, ok=True):
        return run("plan", "--job", self.job, "--destination", self.dest, *inputs, ok=ok)

    def action(self, command, *args, ok=True):
        return run(command, "--job", self.job, *args, ok=ok)

    def rows(self):
        return [json.loads(line) for line in self.action("report").splitlines()]

    def test_multipart(self):
        z, t = self.root / "part.zip", self.root / "part.tgz"
        media = "Fotos/雪/été.jpg"
        same = b"\xff\xd8\xffsynthetic"
        sidecar = json.dumps({"title": "été.jpg", "photoTakenTime": {"timestamp": "946684800"}}).encode()
        entries = [(media, same), ("dup.mov", b"a"), ("dup.mov", b"b"), ("x.bin", b""), ("empty/", b"")]
        pack_zip(z, entries)
        pack_tar(t, [(media + ".supplemental-metadata.json",sidecar), ("á"*80+".txt", b"evidence")])
        (self.src / ".hidden").write_bytes(same)
        before = [hashlib.sha256(p.read_bytes()).digest() for p in (z,t,self.src/".hidden")]
        self.plan(z,t,self.src)
        self.assertEqual(list(self.dest.iterdir()), [])
        self.action("migrate")
        rows = self.rows()
        self.assertEqual(len(rows),8)
        self.assertEqual(len([r for r in rows if r["state"]=="verified"]),7)
        photo = next(r for r in rows if r["path"]==media)
        self.assertTrue(photo["output"].startswith("Library/2000/01/"))
        self.assertEqual(next(r for r in rows if r["kind"]=="sidecar")["media_id"],photo["id"])
        self.assertEqual(len({r["output"] for r in rows if r["path"]=="dup.mov"}),2)
        for r in rows:
            if r["output"]:
                self.assertEqual(hashlib.sha256((self.dest/r["output"]).read_bytes()).hexdigest(),r["sha256"])
        stamps={p:p.stat().st_mtime_ns for p in self.dest.rglob("*") if p.is_file()}
        self.action("resume")
        self.assertEqual(stamps,{p:p.stat().st_mtime_ns for p in stamps})
        self.assertEqual(before,[hashlib.sha256(p.read_bytes()).digest() for p in (z,t,self.src/".hidden")])
        z.unlink()
        t.unlink()
        self.action("verify")
        self.assertEqual(len(self.action("report","--format","sha256").splitlines()),7)

    def test_shared_contents_preserve_logical_records(self):
        for folder in ("album-one","album-two"):
            location=self.src/folder
            location.mkdir()
            (location/"pic.jpg").write_bytes(b"same")
            (location/"metadata.json").write_text(json.dumps({"albumData":{},"title":folder}))
            (location/"pic.jpg.json").write_text(json.dumps({"title":"pic.jpg","description":folder,"photoTakenTime":{"timestamp":"946684800"}}))
        self.plan("--consolidate-exact",self.src)
        self.action("migrate")
        status=json.loads(self.action("status"))["counts"]
        self.assertEqual(status["shared_output_references"],1)
        self.assertEqual(status["physical_files"],5)
        items=[json.loads(line) for line in self.action("catalog").splitlines()]
        media=[r for r in items if r["kind"]=="photo"]
        self.assertEqual(len(media),2)
        self.assertEqual(media[0]["output"],media[1]["output"])
        self.assertNotEqual(media[0]["key"],media[1]["key"])
        self.assertNotEqual(media[0]["album_entry_id"],media[1]["album_entry_id"])
        self.assertEqual({m["metadata"]["description"] for m in media},{"album-one","album-two"})
        self.assertEqual(len(self.action("report","--format","sha256").splitlines()),5)

    def test_manual_resolution_preserves_alternatives(self):
        (self.src/"image").write_bytes(b"\x89PNG\r\n\x1a\nsynthetic")
        (self.src/"truncated.json").write_text(json.dumps({"title":"image","photoTakenTime":{"timestamp":"42"},"geoData":{"latitude":0},"geoDataExif":{"latitude":12}}))
        self.plan(self.src)
        self.action("migrate")
        rows=self.rows()
        photo=next(r for r in rows if r["kind"]=="photo")
        auxiliary=next(r for r in rows if r["kind"]=="sidecar")
        self.action("resolve","--sidecar",auxiliary["id"],"--media",photo["id"])
        record=json.loads(self.action("catalog"))
        self.assertEqual(record["metadata"]["rule"],"manual")
        self.assertEqual(record["metadata"]["provider_gps"]["latitude"],0)
        self.assertEqual(record["metadata"]["exif_gps"]["latitude"],12)
        self.assertEqual(record["output"],photo["output"])
        (self.dest/auxiliary["output"]).write_bytes(b"altered")
        self.action("catalog",ok=False)

    def test_existing_bytes_and_verify(self):
        (self.src/"file.png").write_bytes(b"first")
        self.plan(self.src)
        output=self.dest/self.rows()[0]["output"]
        output.parent.mkdir(parents=True)
        output.write_bytes(b"other")
        self.action("migrate",ok=False)
        self.assertEqual(output.read_bytes(),b"other")
        output.unlink()
        self.action("resume")
        output.write_bytes(b"third")
        self.action("verify",ok=False)
        self.assertEqual(self.rows()[0]["state"],"failed")

    def test_stale_plan_preflight(self):
        (self.src/"a").write_bytes(b"a")
        (self.src/"b").write_bytes(b"b")
        self.plan(self.src)
        (self.src/"b").write_bytes(b"x")
        self.action("migrate",ok=False)
        self.assertEqual(list(self.dest.iterdir()),[])

    def test_removed_source(self):
        (self.src/"file").touch()
        self.plan(self.src)
        (self.src/"file").unlink()
        self.action("resume",ok=False)

    def test_refuse_input_links_and_overlap(self):
        (self.src/"linked").symlink_to(self.dest)
        self.plan(self.src,ok=False)
        self.assertFalse(json.loads(self.action("status"))["plan_ready"])
        run("plan","--job",self.src/"nested","--destination",self.dest,self.src,ok=False)
        self.assertFalse((self.src/"nested").exists())

    def test_reject_unsafe_archive(self):
        z=self.root/"bad.zip"
        pack_zip(z,[("../outside",b"data")])
        self.plan(z,ok=False)
        self.action("migrate",ok=False)
        self.assertFalse((self.root/"outside").exists())

    def test_corrupt_archives(self):
        for suffix, pack in [("zip",pack_zip),("tgz",pack_tar)]:
            p=self.root/("part."+suffix)
            pack(p,[("media.jpg",b"sample")])
            p.write_bytes(p.read_bytes()[:-7])
            self.job=self.root/("job-"+suffix)
            self.plan(p,ok=False)
            self.assertFalse(json.loads(self.action("status"))["plan_ready"])

    def test_conflicting_json(self):
        z=self.root/"part.zip"
        metadata=b'{"title":"x.jpg","photoTakenTime":{"timestamp":"1234567890"}}'
        pack_zip(z,[("x.jpg",b"image"),("x.jpg.json",metadata),("x.jpg.supplemental-metadata.json",metadata),("other.jpg.json",metadata)])
        self.plan(z)
        self.action("migrate")
        rows=self.rows()
        self.assertTrue(rows[0]["output"].startswith("Library/Unknown-Date/"))
        self.assertEqual([r["sidecar_match"] for r in rows[1:]],["ambiguous","ambiguous","orphan"])

    def test_no_follow_output_symlinks(self):
        (self.src/"x.jpg").write_bytes(b"photo")
        self.plan(self.src)
        (self.dest/"Library").symlink_to(self.src,target_is_directory=True)
        self.action("migrate",ok=False)
        self.assertEqual(list(self.src.iterdir()),[self.src/"x.jpg"])

    def test_changed_destination(self):
        (self.src/"x.png").touch()
        self.plan(self.src)
        self.dest.rename(self.root/"detached")
        self.dest.mkdir()
        self.action("migrate",ok=False)
        self.assertEqual(list(self.dest.iterdir()),[])

    def test_recover_after_publish_before_checkpoint(self):
        (self.src/"a.jpg").write_bytes(b"photo")
        self.plan(self.src)
        output=self.dest/self.rows()[0]["output"]
        output.parent.mkdir(parents=True)
        shutil.copyfile(self.src/"a.jpg",output)
        stamp=output.stat().st_mtime_ns
        self.action("resume")
        self.assertEqual(output.stat().st_mtime_ns,stamp)
        self.assertEqual(self.rows()[0]["state"],"verified")


if __name__ == "__main__":
    unittest.main(verbosity=2)
