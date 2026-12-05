"""Measure plan, migrate and independent verify on a generated ZIP, in a fresh directory."""
import argparse
import hashlib
import json
from pathlib import Path
import platform
import resource
import subprocess
import sys
import tempfile
import time
import zipfile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--files", type=int, default=1000)
    parser.add_argument("--binary", type=Path, default=Path("target/release/archiveferry"))
    args=parser.parse_args()
    if args.files<1:
        parser.error("--files must be positive")
    binary=args.binary.resolve()
    with tempfile.TemporaryDirectory() as temp:
        root=Path(temp)
        part=root/"part.zip"
        dest=root/"destination"
        dest.mkdir()
        job=root/"job"
        with zipfile.ZipFile(part,"w",zipfile.ZIP_DEFLATED) as z:
            for i in range(args.files):
                # Independent 1 KiB streams. This is a file-count workload.
                z.writestr(f"Fotos/{i}.jpg",hashlib.sha256(str(i).encode()).digest()*32)
        result={"files":args.files,"bytes_per_file":1024,"compressed_bytes":part.stat().st_size,
                "os":platform.system(),"arch":platform.machine(),
                "version":subprocess.check_output([binary,"--version"],text=True).strip()}
        for operation, extra in [("plan",["--destination",dest,part]),("migrate",[]),("verify",[])]:
            start=time.monotonic()
            report=subprocess.check_output([binary,operation,"--job",job,*extra],text=True)
            result[operation+"_seconds"]=round(time.monotonic()-start,3)
        counts=json.loads(report)["counts"]
        if counts["verified_files"]!=args.files or counts["failed_files"]:
            raise SystemExit("fixture reconciliation failed")
        result["verified_files"]=counts["verified_files"]
        rss=resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
        result["peak_child_rss_bytes"]=rss if sys.platform=="darwin" else rss*1024
        print(json.dumps(result))


if __name__=="__main__":
    main()
