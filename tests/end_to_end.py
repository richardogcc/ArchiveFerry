"""Black-box preservation and recovery checks. Only generated inputs in a private tempdir."""
import contextlib
import fcntl
import hashlib
import io
import json
import os
from pathlib import Path
import sqlite3
import shutil
import subprocess
import tarfile
import tempfile
import time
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

    @unittest.skipUnless(shutil.which("exiftool"),"optional ExifTool integration")
    def test_restored_date_readback_and_recovery(self):
        image=(Path(__file__).parent/"fixtures/red-16x16.jpg").read_bytes()
        (self.src/"photo.jpg").write_bytes(image)
        (self.src/"photo.jpg.json").write_text(json.dumps({"title":"photo.jpg","photoTakenTime":{"timestamp":"946684800"}}))
        self.plan(self.src)
        self.action("migrate")
        media=next(r for r in self.rows() if r["kind"]=="photo")
        restored=json.loads(self.action("restore-date","--media",media["id"]))
        out=self.dest/restored["output"]
        before=out.stat().st_mtime_ns
        fields=json.loads(subprocess.check_output(["exiftool","-j","-DateTimeOriginal","-OffsetTimeOriginal",out]))[0]
        self.assertEqual((fields["DateTimeOriginal"],fields["OffsetTimeOriginal"]),("2000:01:01 00:00:00","+00:00"))
        self.assertEqual(hashlib.sha256(out.read_bytes()).hexdigest(),restored["processed_sha256"])
        self.assertEqual((self.dest/media["output"]).read_bytes(),image)
        self.assertEqual((self.src/"photo.jpg").read_bytes(),image)
        self.action("restore-date","--media",media["id"])
        self.assertEqual(before,out.stat().st_mtime_ns)
        backups=list(self.job.glob("before-v3-*.sqlite"))
        self.assertEqual(len(backups),1)
        with contextlib.closing(sqlite3.connect(backups[0])) as backup:
            self.assertEqual(backup.execute("PRAGMA user_version").fetchone()[0],2)
            self.assertEqual(backup.execute("PRAGMA integrity_check").fetchone()[0],"ok")
        self.action("verify")
        self.assertIn(restored["output"],self.action("report","--format","sha256"))
        self.assertIn("restore-date",self.action("audit"))
        out.write_bytes(b"damage")
        self.action("verify",ok=False)
        self.assertEqual(json.loads(self.action("status"))["counts"]["verified_derivatives"],0)

    def test_embedded_trailer_preserved(self):
        image=(Path(__file__).parent/"fixtures/red-16x16.jpg").read_bytes()+b"synthetic-video-trailer"
        (self.src/"motion.jpg").write_bytes(image)
        (self.src/"motion.jpg.json").write_text(json.dumps({"title":"motion.jpg","photoTakenTime":{"timestamp":"946684800"}}))
        self.plan(self.src)
        self.action("migrate")
        media=next(r for r in self.rows() if r["kind"]=="photo")
        self.action("restore-date","--media",media["id"],ok=False)
        self.assertFalse((self.dest/"Derivatives").exists())
        self.assertEqual((self.dest/media["output"]).read_bytes(),image)

    def test_job_lock_is_exclusive(self):
        (self.src/"a").touch()
        self.plan(self.src)
        with (self.job/"job.lock").open("rb") as held:
            fcntl.flock(held,fcntl.LOCK_EX|fcntl.LOCK_NB)
            self.action("migrate",ok=False)
        self.assertEqual(list(self.dest.iterdir()),[])
        self.action("resume")

    def test_archive_checksum_is_enforced(self):
        part=self.root/"damaged.zip"
        with zipfile.ZipFile(part,"w",zipfile.ZIP_STORED) as out:
            out.writestr("photo.jpg",b"preservation-fixture")
        part.write_bytes(part.read_bytes().replace(b"preservation-fixture",b"preservation-changed"))
        self.plan(part,ok=False)
        self.assertFalse(json.loads(self.action("status"))["plan_ready"])

    def test_real_process_interruption(self):
        for i in range(120):
            (self.src/f"{i:04}.png").write_bytes(f"entry {i}".encode())
        self.plan(self.src)
        proc=subprocess.Popen([CLI,"migrate","--job",self.job],stdout=subprocess.DEVNULL,stderr=subprocess.PIPE)
        try:
            until=time.monotonic()+15
            while not list(self.dest.glob("Library/Unknown-Date/*.png")):
                self.assertIsNone(proc.poll())
                self.assertLess(time.monotonic(),until)
                time.sleep(0.001)
            proc.kill()
            proc.wait(timeout=10)
            self.assertLess(proc.returncode,0)
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait()
            proc.stderr.close()
        self.action("resume")
        values=json.loads(self.action("verify"))["counts"]
        self.assertEqual(values["verified_files"],120)
        self.assertEqual(len(list(self.dest.rglob("*.png"))),120)

    def test_owned_partial_requires_the_recorded_identity_and_prefix(self):
        (self.src/"file.png").write_bytes(b"abcdef")
        self.plan(self.src)
        row=self.rows()[0]
        dest=self.dest/row["output"]
        dest.parent.mkdir(parents=True)
        dest.write_bytes(b"abX")
        with contextlib.closing(sqlite3.connect(self.job/"inventory.sqlite")) as db:
            db.execute("CREATE TABLE IF NOT EXISTS partial_copies(output TEXT PRIMARY KEY, sha TEXT, identity TEXT)")
            db.execute("INSERT INTO partial_copies VALUES(?,?,?)",(row["output"],row["sha256"],f"{dest.stat().st_dev}:{dest.stat().st_ino}"))
            db.commit()
        self.action("resume",ok=False)
        self.assertEqual(dest.read_bytes(),b"abX")
        dest.write_bytes(b"abc")
        foreign=dest.with_name("replacement")
        foreign.write_bytes(b"abc")
        dest.rename(dest.with_name("old-partial"))
        foreign.rename(dest)
        self.action("resume",ok=False)
        self.assertEqual(dest.read_bytes(),b"abc")
        dest.unlink()
        dest.with_name("old-partial").rename(dest)
        self.action("resume")
        self.assertEqual(dest.read_bytes(),b"abcdef")
        with contextlib.closing(sqlite3.connect(self.job/"inventory.sqlite")) as db:
            self.assertEqual(db.execute("SELECT count(*) FROM partial_copies").fetchone()[0],0)

    def test_destination_lock_conflict(self):
        (self.src/"file.png").write_bytes(b"photo")
        self.plan(self.src)
        lock=self.dest/".archiveferry-write.lock"
        lock.write_bytes(b"existing private file")
        self.action("migrate",ok=False)
        self.assertEqual(lock.read_bytes(),b"existing private file")
        lock.write_bytes(b"")
        with lock.open("r+b") as held:
            fcntl.flock(held,fcntl.LOCK_EX|fcntl.LOCK_NB)
            self.action("migrate",ok=False)
        self.action("resume")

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

    def test_takeout_truncated_numbered_unicode_and_modern_album(self):
        z = self.root / "takeout.zip"
        nfd_name = "Vacaciones/e\u0301te\u0301.jpg"
        nfc_json = "Vacaciones/été.jpg.supplemental-metadata.json"
        modern_album = json.dumps({
            "title": "Vacaciones",
            "access": "protected",
            "date": {"timestamp": "946684800"},
            "geoData": {"latitude": 40.4, "longitude": -3.7},
        }).encode()
        pack_zip(z, [
            (nfd_name, b"\xff\xd8\xffnfd"),
            (nfc_json, json.dumps({"title": "été.jpg", "photoTakenTime": {"timestamp": "946684800"}}).encode()),
            ("Vacaciones/long_camera_photo.jpg", b"\xff\xd8\xfflong"),
            ("Vacaciones/long_camera_photo.jpg.supplemental-meta.json", json.dumps({"title": "long_camera_photo.jpg", "photoTakenTime": {"timestamp": "946684800"}}).encode()),
            ("Vacaciones/IMG_001(1).jpg", b"\xff\xd8\xffnum"),
            ("Vacaciones/IMG_001.jpg(1).json", json.dumps({"title": "IMG_001.jpg", "photoTakenTime": {"timestamp": "946684800"}}).encode()),
            ("Vacaciones/metadata.json", modern_album),
            ("CaseTest/Photo.jpg", b"\xff\xd8\xffcase1"),
            ("CaseTest/photo.jpg", b"\xff\xd8\xffcase2"),
        ])
        self.plan(z)
        self.action("migrate")
        rows = self.rows()
        album = next(r for r in rows if r["path"] == "Vacaciones/metadata.json")
        self.assertEqual(album["kind"], "album")
        status = json.loads(self.action("status"))
        self.assertEqual(status["counts"]["unresolved_sidecars"], 0)
        self.assertTrue(status["space_sufficient"])
        # Non-colliding filename preserved cleanly without forced hash suffix
        long_photo = next(r for r in rows if r["path"] == "Vacaciones/long_camera_photo.jpg")
        self.assertEqual(long_photo["output"], "Library/2000/01/long_camera_photo.jpg")
        # Case-insensitive collision gets deterministic suffixes
        case_outputs = {r["output"] for r in rows if r["path"].startswith("CaseTest/")}
        self.assertEqual(len(case_outputs), 2)
        self.assertTrue(all("--" in o for o in case_outputs))
        # Catalog links all three photos to the modern album without requiring albumData
        catalog_items = [json.loads(line) for line in self.action("catalog", "--skip-verify").splitlines()]
        vac_media = [c for c in catalog_items if c["kind"] == "photo" and c["path"].startswith("Vacaciones/")]
        self.assertEqual(len(vac_media), 3)
        self.assertTrue(all(c["album_entry_id"] == album["id"] for c in vac_media))

    def test_report_formats_escaping_and_redaction(self):
        evil_name = "=CMD|'calc'!A0_<script>.jpg"
        (self.src / evil_name).write_bytes(b"\xff\xd8\xffevil")
        (self.src / (evil_name + ".json")).write_text(json.dumps({
            "title": evil_name,
            "description": "<script>alert(1)</script>",
            "photoTakenTime": {"timestamp": "946684800"},
        }))
        self.plan(self.src)
        self.action("migrate")

        csv_out = self.action("report", "--format", "csv")
        self.assertIn("'=CMD|", csv_out)

        html_out = self.action("report", "--format", "html")
        self.assertNotIn("<script>", html_out)
        self.assertIn("&lt;script&gt;", html_out)

        md_out = self.action("report", "--format", "markdown")
        self.assertIn("# ArchiveFerry Migration Report", md_out)

        redacted = [json.loads(line) for line in self.action("report", "--redact").splitlines()]
        self.assertTrue(all(r["account"].startswith("redacted:account:") for r in redacted))
        self.assertTrue(all(r["path"].startswith("redacted:path:") for r in redacted))
        self.assertNotIn(evil_name, json.dumps(redacted))

    def test_export_xmp_and_layout_template(self):
        motion = (Path(__file__).parent / "fixtures/red-16x16.jpg").read_bytes() + b"synthetic-motion-trailer"
        (self.src / "pixel.jpg").write_bytes(motion)
        (self.src / "pixel.jpg.json").write_text(json.dumps({
            "title": "pixel.jpg",
            "description": "Family <trip> & fun",
            "favorited": True,
            "photoTakenTime": {"timestamp": "946684800"},
        }))
        self.plan("--template", "year-month-day", self.src)
        self.action("migrate", "--profile", "performance")
        media = next(r for r in self.rows() if r["kind"] == "photo")
        self.assertEqual(media["output"], "Library/2000/01/01/pixel.jpg")
        xmp_res = json.loads(self.action("export-xmp", "--media", media["id"]))
        xmp_path = self.dest / xmp_res["xmp_output"]
        xmp_text = xmp_path.read_text()
        self.assertIn("<photoshop:DateCreated>2000-01-01T00:00:00Z</photoshop:DateCreated>", xmp_text)
        self.assertIn("Family &lt;trip&gt; &amp; fun", xmp_text)
        self.assertIn("<xmp:Rating>5</xmp:Rating>", xmp_text)
        self.assertEqual((self.dest / media["output"]).read_bytes(), motion)
        self.action("verify")
        self.assertIn(xmp_res["xmp_output"], self.action("report", "--format", "sha256"))

    def test_quarantine_isolates_symlinks_and_preserves_valid_files(self):
        (self.src / "good.jpg").write_bytes(b"\xff\xd8\xffgood")
        (self.src / "bad-link").symlink_to(self.dest)
        self.plan("--quarantine-errors", self.src)
        status = json.loads(self.action("status"))["counts"]
        self.assertEqual(status["quarantined_entries"], 1)
        self.assertEqual(status["planned_files"], 1)
        self.action("migrate")
        self.action("verify")
        q_manifests = list((self.dest / "Quarantine").glob("quarantine-*.jsonl"))
        self.assertEqual(len(q_manifests), 1)
        self.assertIn("bad-link", q_manifests[0].read_text())

    @unittest.skipUnless(shutil.which("exiftool"), "optional ExifTool integration")
    def test_restore_batch_persistent_exiftool_and_motion_fallback(self):
        img = (Path(__file__).parent / "fixtures/red-16x16.jpg").read_bytes()
        motion = img + b"synthetic-mp4-trailer"
        (self.src / "normal.jpg").write_bytes(img)
        (self.src / "normal.jpg.json").write_text(json.dumps({
            "title": "normal.jpg",
            "description": "Madrid sunset",
            "favorited": True,
            "photoTakenTime": {"timestamp": "946684800"},
            "geoData": {"latitude": 40.4168, "longitude": -3.7038, "altitude": 667.0},
        }))
        (self.src / "motion.jpg").write_bytes(motion)
        (self.src / "motion.jpg.json").write_text(json.dumps({
            "title": "motion.jpg",
            "description": "Pixel motion",
            "photoTakenTime": {"timestamp": "946684800"},
        }))
        self.plan(self.src)
        self.action("migrate")
        res = json.loads(self.action("restore-batch"))
        self.assertEqual(res["restored_embedded"], 1)
        self.assertEqual(res["exported_xmp_fallback"], 1)
        self.assertEqual(res["errors"], 0)
        self.action("verify")
        # Originals remain untouched
        rows = self.rows()
        normal_row = next(r for r in rows if r["path"] == "normal.jpg")
        motion_row = next(r for r in rows if r["path"] == "motion.jpg")
        self.assertEqual((self.dest / normal_row["output"]).read_bytes(), img)
        self.assertEqual((self.dest / motion_row["output"]).read_bytes(), motion)

    def test_albums_inspect_dedup_and_incremental_diff(self):
        img = (Path(__file__).parent / "fixtures/red-16x16.jpg").read_bytes()
        album_dir = self.src / "Trip"
        album_dir.mkdir()
        (album_dir / "IMG_100.jpg").write_bytes(img)
        (album_dir / "IMG_100.mov").write_bytes(b"\x00\x00\x00\x14ftypqt  synthetic")
        (album_dir / "IMG_100-edited.jpg").write_bytes(img[:2] + b"\xff\xfe\x00\x06edit" + img[2:])
        (album_dir / "metadata.json").write_text(json.dumps({
            "title": "Trip 2024",
            "access": "protected",
            "date": {"timestamp": "946684800"},
        }))
        self.plan(self.src)
        self.action("migrate")

        # 1. Albums export
        alb = json.loads(self.action("export-albums", "--mode", "manifests"))
        self.assertEqual(alb["exported_manifests"], 1)
        self.assertFalse(alb["native_nas_album_created"])
        self.assertTrue((self.dest / alb["index_manifest"]).is_file())

        # 2. Inspect detects Live Photo pair
        insp = json.loads(self.action("inspect"))
        self.assertEqual(insp["live_photo_pairs_detected"], 1)

        # 3. Dedup detects edited variant without deleting anything
        dd = json.loads(self.action("dedup", "--perceptual"))
        self.assertFalse(dd["destructive_actions_taken"])
        self.assertEqual(dd["edited_variant_groups"], 1)

        # 4. Incremental second export reusing previous outputs + diff
        src2 = self.root / "export2"
        (src2 / "Moved").mkdir(parents=True)
        (src2 / "Moved" / "IMG_100.jpg").write_bytes(img)
        (src2 / "Moved" / "brand_new.jpg").write_bytes(img[:2] + b"\xff\xfe\x00\x05new" + img[2:])
        job2 = self.root / "job2"
        run("plan", "--job", job2, "--destination", self.dest, "--previous-job", self.job, src2)
        diff = json.loads(run("diff", "--previous-job", self.job, "--job", job2))
        self.assertFalse(diff["auto_deletions_performed"])
        self.assertEqual(diff["counts"]["moved_or_renamed"], 1)
        self.assertEqual(diff["counts"]["new"], 1)
        self.assertGreaterEqual(diff["counts"]["disappeared_from_source"], 2)
        run("migrate", "--job", job2)
        run("verify", "--job", job2)

    def test_config_parallel_verify_completions_apple_photos_and_exit_codes(self):
        bundle = self.root / "Family.photoslibrary"
        (bundle / "originals" / "0").mkdir(parents=True)
        (bundle / "database").mkdir(parents=True)
        (bundle / "database" / "Photos.sqlite").write_bytes(b"do-not-read")
        for i in range(20):
            (bundle / "originals" / "0" / f"P{i:02}.jpg").write_bytes(f"\xff\xd8\xff{i}".encode())

        cfg = self.root / "ferry.toml"
        cfg.write_text(
            f'account = "apple-test"\n'
            f'destination = "{self.dest}"\n'
            f'template = "year-month"\n'
            f'profile = "balanced"\n'
            f'workers = 4\n'
        )
        run("--config", cfg, "plan", "--job", self.job, "--source", "apple-photos", bundle)
        rows = self.rows()
        # Only originals/ files inventoried; Photos.sqlite never touched
        self.assertEqual(len([r for r in rows if r["kind"] == "photo"]), 20)
        self.assertFalse(any("Photos.sqlite" in r["path"] for r in rows))
        run("--config", cfg, "migrate", "--job", self.job, "--progress")
        run("--config", cfg, "verify", "--job", self.job)

        # Shell completions emit subcommands
        comp = run("completions", "zsh")
        self.assertIn("push-immich", comp)

        # Corrupt one output and assert verification exit code 3
        first_out = self.dest / next(r["output"] for r in rows if r["output"])
        first_out.write_bytes(b"corrupted")
        p = subprocess.run([CLI, "verify", "--job", self.job], capture_output=True, text=True)
        self.assertEqual(p.returncode, 3)

    def test_conflicts_json_and_push_immich_over_local_http(self):
        import http.server
        import threading

        (self.src / "Album").mkdir()
        (self.src / "Album" / "pic.jpg").write_bytes(b"\xff\xd8\xffimmich-test")
        (self.src / "Album" / "pic.jpg.json").write_text(json.dumps({
            "title": "pic.jpg",
            "photoTakenTime": {"timestamp": "946684800"},
        }))
        (self.src / "Album" / "metadata.json").write_text(json.dumps({
            "title": "Summer",
            "access": "protected",
            "date": {"timestamp": "946684800"},
        }))
        (self.src / "Album" / "orphan.json").write_text(json.dumps({
            "title": "missing.jpg",
            "photoTakenTime": {"timestamp": "946684800"},
        }))
        self.plan(self.src)
        conflicts = json.loads(self.action("conflicts"))
        self.assertEqual(conflicts["count"], 1)
        self.action("migrate")

        received = {"pings": 0, "uploads": 0, "albums": 0, "api_keys": set()}

        class Handler(http.server.BaseHTTPRequestHandler):
            def log_message(self, format, *args):
                pass

            def do_GET(self):
                received["api_keys"].add(self.headers.get("x-api-key"))
                if self.path == "/api/server/ping":
                    received["pings"] += 1
                    self.send_response(200)
                    self.end_headers()
                    self.wfile.write(b'{"res":"pong"}')
                else:
                    self.send_response(404)
                    self.end_headers()

            def do_POST(self):
                received["api_keys"].add(self.headers.get("x-api-key"))
                length = int(self.headers.get("Content-Length", "0"))
                _ = self.rfile.read(length)
                if self.path == "/api/assets":
                    received["uploads"] += 1
                    self.send_response(201)
                    self.end_headers()
                    self.wfile.write(b'{"id":"asset-1","status":"created"}')
                elif self.path == "/api/albums":
                    received["albums"] += 1
                    self.send_response(201)
                    self.end_headers()
                    self.wfile.write(b'{"id":"album-1"}')
                else:
                    self.send_response(404)
                    self.end_headers()

        try:
            server = http.server.HTTPServer(("127.0.0.1", 0), Handler)
        except PermissionError:
            self.skipTest("loopback socket bind restricted")
        port = server.server_address[1]
        t = threading.Thread(target=server.serve_forever, daemon=True)
        t.start()
        try:
            if not shutil.which("curl"):
                self.skipTest("curl unavailable for Immich HTTP test")
            env = dict(os.environ, ARCHIVEFERRY_IMMICH_API_KEY="test-local-token")
            p = subprocess.run(
                [CLI, "push-immich", "--job", str(self.job), "--url", f"http://127.0.0.1:{port}", "--create-albums"],
                capture_output=True,
                text=True,
                env=env,
            )
            if p.returncode != 0 and "Failed to connect to 127.0.0.1" in p.stderr:
                self.skipTest("loopback outbound connect blocked by sandbox")
            self.assertEqual(p.returncode, 0, p.stderr)
            res = json.loads(p.stdout)
            self.assertEqual(res["uploaded"], 1)
            self.assertEqual(res["albums_created"], 1)
            self.assertEqual(received["pings"], 1)
            self.assertEqual(received["api_keys"], {"test-local-token"})
        finally:
            server.shutdown()
            server.server_close()


if __name__ == "__main__":
    unittest.main(verbosity=2)
