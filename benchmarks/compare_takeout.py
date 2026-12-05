"""Compare byte-preserving directory exports using a generated Takeout-shaped fixture."""
import argparse
import collections
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile
import time


def digest(data):
    return hashlib.sha256(data).hexdigest()


def fixture(root, count):
    year=root/"Photos from 2000"
    year.mkdir(parents=True)
    red=(Path(__file__).resolve().parents[1]/"tests/fixtures/red-16x16.jpg").read_bytes()
    for i in range(count):
        name=f"photo-{i:06}.jpg"
        comment=f"synthetic-{i}".encode()
        # Insert a legal JPEG comment, producing distinct binaries without changing pixels.
        (year/name).write_bytes(red[:2]+b"\xff\xfe"+(2+len(comment)).to_bytes(2,"big")+comment+red[2:])
        meta={"title":name,"description":f"fixture {i}","photoTakenTime":{"timestamp":str(946684800+i)}}
        (year/(name+".json")).write_text(json.dumps(meta))
    return {f.relative_to(root):digest(f.read_bytes()) for f in year.iterdir()}


def measure(kind,tool,count):
    with tempfile.TemporaryDirectory() as temp:
        base=Path(temp)
        src=base/"Takeout/Google Photos"
        before=fixture(src,count)
        dest=base/"output"
        dest.mkdir()
        job=base/"job"
        if kind=="archiveferry":
            commands=[[tool,"plan","--job",job,"--destination",dest,src],[tool,"migrate","--job",job]]
        else:
            commands=[[tool,"--no-interactive","--input",src,"--output",dest,"--albums","json",
                       "--keep-input","--no-write-exif","--no-guess-from-name","--fix-extensions","none","--no-save-log"]]
        start=time.monotonic()
        for cmd in commands:
            run=subprocess.run(cmd,cwd=base,capture_output=True,timeout=600)
            if run.returncode:
                raise RuntimeError(f"{kind} exited {run.returncode}: {run.stdout[-1800:]!r} {run.stderr[-800:]!r}")
        duration=time.monotonic()-start
        outputs=collections.Counter(digest(p.read_bytes()) for p in dest.rglob("*") if p.is_file() and not p.is_symlink())
        after={p.relative_to(src):digest(p.read_bytes()) for p in src.rglob("*") if p.is_file()}
        return {"tool":kind,"seconds":round(duration,4),"media":count,"source_unchanged":before==after,
                "media_hashes_found":sum(outputs[h]>0 for p,h in before.items() if p.suffix==".jpg"),
                "sidecar_hashes_found":sum(outputs[h]>0 for p,h in before.items() if p.suffix==".json")}


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--archiveferry",type=Path,required=True)
    p.add_argument("--gpth-neo",type=Path,required=True)
    p.add_argument("--assets",type=int,default=1000)
    p.add_argument("--runs",type=int,default=3)
    args=p.parse_args()
    if args.assets<1 or args.runs<1:
        p.error("positive counts required")
    commands=[("archiveferry",args.archiveferry.resolve()),("gpth_neo",args.gpth_neo.resolve())]
    for trial in range(args.runs):
        for kind,tool in commands[::1 if trial%2==0 else -1]:
            row=measure(kind,tool,args.assets)
            print(json.dumps({"trial":trial+1,**row}),flush=True)
