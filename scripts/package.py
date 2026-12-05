"""Build, attribute, extract and test a host package from a clean Git revision."""
import argparse
import datetime
import gzip
import hashlib
import json
import os
import re
from pathlib import Path
import shutil
import subprocess
import tarfile
import tempfile


def output(*args):
    return subprocess.check_output(args, text=True).strip()


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def sha(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def write_json(path, value):
    path.write_text(json.dumps(value, indent=2, sort_keys=True) + "\n")


def collect_dependencies(package, host, commit, version, date, archive_name):
    meta = json.loads(output("cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", host))
    tree = output("cargo", "tree", "--locked", "-p", "archiveferry", "--edges", "normal,build",
                  "--target", host, "--prefix", "none", "--format", "{p}")
    selected = {tuple(line.split()[:2]) for line in tree.splitlines()}
    packages = [p for p in meta["packages"] if (p["name"], "v" + p["version"]) in selected]
    ids = {p["id"]: "SPDXRef-" + re.sub(r"[^A-Za-z0-9.-]","-",p["name"]+"-"+p["version"]) for p in packages}
    require(len(set(ids.values()))==len(packages),"Overlapping normalized SPDX identifiers")
    relationships = []
    inventory = []
    lock = __import__("tomllib").loads(Path("Cargo.lock").read_text())
    hashes = {(p["name"],p["version"]):p.get("checksum") for p in lock["package"]}
    for p in packages:
        name, v = p["name"], p["version"]
        location = f"https://crates.io/api/v1/crates/{name}/{v}/download" if p["source"] else f"https://github.com/richardogcc/ArchiveFerry/tree/{commit}"
        info = {"SPDXID": ids[p["id"]], "name": name, "versionInfo": v, "downloadLocation": location,
                "licenseDeclared": (p["license"] or "NOASSERTION").replace("/", " OR "),
                "licenseConcluded":"NOASSERTION","copyrightText":"NOASSERTION","filesAnalyzed":False}
        digest = hashes[(name,v)]
        if digest:
            info["checksums"] = [{"algorithm":"SHA256","checksumValue":digest}]
        inventory.append(info)
        if p["source"] is None:
            continue
        root = Path(p["manifest_path"]).parent
        notices = [f for f in root.rglob("*") if f.is_file() and f.name.upper().startswith(
            ("LICENSE", "LICENCE", "COPYING", "COPYRIGHT", "NOTICE", "UNLICENSE")) and f.stat().st_size < 4_000_000]
        if p.get("license_file"):
            notices.append(root / p["license_file"])
        require(notices, f"Review missing attribution for {name} {v}")
        for f in notices:
            dest = package / "licenses" / f"{name}-{v}" / f.relative_to(root)
            dest.parent.mkdir(parents=True,exist_ok=True)
            shutil.copyfile(f,dest)
    for node in meta["resolve"]["nodes"]:
        if node["id"] in ids:
            for dep in node["deps"]:
                if dep["pkg"] in ids and any(d["kind"]!="dev" for d in dep["dep_kinds"]):
                    relationships.append({"spdxElementId":ids[node["id"]],"relationshipType":"DEPENDS_ON",
                                          "relatedSpdxElement":ids[dep["pkg"]]})
    compiler = Path(output("rustc","--print","sysroot")) / "share/doc/rust"
    notice_dir = package/"licenses/rust-runtime"
    shutil.copytree(compiler/"licenses",notice_dir)
    shutil.copyfile(compiler/"COPYRIGHT-library.html",notice_dir/"COPYRIGHT-library.html")
    doc = {"spdxVersion":"SPDX-2.3","SPDXID":"SPDXRef-DOCUMENT","dataLicense":"CC0-1.0","name":archive_name,
           "documentNamespace":f"https://github.com/richardogcc/ArchiveFerry/sbom/{commit}/{host}",
           "creationInfo":{"created":date,"creators":["Tool: ArchiveFerry-local-packager-"+version]},
           "documentDescribes":["SPDXRef-archiveferry-"+version],"packages":inventory,"relationships":relationships}
    write_json(package/"sbom.spdx.json",doc)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out",type=Path,default=Path("dist"))
    opts=parser.parse_args()
    require(not output("git","status","--porcelain"), "Commit all changes before packaging")
    commit=output("git","rev-parse","HEAD")
    epoch=int(output("git","show","-s","--format=%ct",commit))
    date=datetime.datetime.fromtimestamp(epoch,datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    rust=output("rustc","-vV")
    host=next(line.split(": ")[1] for line in rust.splitlines() if line.startswith("host: "))
    require(host in {"aarch64-apple-darwin","x86_64-unknown-linux-gnu","aarch64-unknown-linux-gnu"},"Host package outside verified matrix")
    meta=json.loads(output("cargo","metadata","--locked","--format-version","1","--no-deps"))
    version=next(p["version"] for p in meta["packages"] if p["name"]=="archiveferry")
    name=f"archiveferry-{version}-{host}"
    opts.out.mkdir(parents=True,exist_ok=True)
    with tempfile.TemporaryDirectory() as work:
        work=Path(work)
        package=work/name
        package.mkdir()
        target=work/"build"
        env=dict(os.environ,CARGO_TARGET_DIR=str(target))
        env["CARGO_ENCODED_RUSTFLAGS"]="\x1f".join("--remap-path-prefix="+str(path)+"="+replacement for path,replacement in
            [(Path.home(),"/build/home"),(Path.cwd(),"/build/source"),(work,"/build/work")])
        subprocess.run(["cargo","build","--locked","--release","-p","archiveferry"],env=env,check=True)
        shutil.copy2(target/"release/archiveferry",package/"archiveferry")
        for f in ["LICENSE","NOTICE","README.md","README.es.md","THIRD_PARTY_NOTICES.md","CHANGELOG.md","ROADMAP.md","docker-compose.yml"]:
            shutil.copyfile(f,package/f)
        shutil.copytree("docs",package/"docs")
        shutil.copytree("benchmarks",package/"benchmarks")
        for document in package.rglob("*.md"):
            for target_link in re.findall(r"\]\(([^)#]+)\)",document.read_text()):
                if "://" not in target_link:
                    require((document.parent/target_link).exists(),f"Missing packaged link in {document.name}: {target_link}")
        collect_dependencies(package,host,commit,version,date,name)
        write_json(package/"platform.json",{"version":version,"commit":commit,"target":host,"rustc":rust.splitlines()[0],
                   "binary_sha256":sha(package/"archiveferry"),"signing":"unsigned","schema_reader":[1,2,3]})
        archive=work/(name+".tar.gz")
        with archive.open("wb") as file, gzip.GzipFile(filename="",fileobj=file,mode="wb",mtime=0) as compressed, tarfile.open(fileobj=compressed,mode="w") as tar:
            for path in [package,*sorted(package.rglob("*"))]:
                info=tar.gettarinfo(str(path),str(path.relative_to(work)))
                info.uid=info.gid=0
                info.uname=info.gname=""
                info.mtime=epoch
                info.mode=0o755 if path.is_dir() or path==package/"archiveferry" else 0o644
                if path.is_file():
                    with path.open("rb") as stream:
                        tar.addfile(info,stream)
                else:
                    tar.addfile(info)
        unpack=work/"unpacked"
        with tarfile.open(archive) as tar:
            tar.extractall(unpack,filter="data")
        binary=unpack/name/"archiveferry"
        require(sha(binary)==sha(package/"archiveferry"),"extracted binary differs")
        subprocess.run(["python3","tests/end_to_end.py"],env=dict(os.environ,ARCHIVEFERRY_BIN=str(binary)),check=True)
        subprocess.run([binary,"doctor"],check=True)
        require(not output("git","status","--porcelain") and output("git","rev-parse","HEAD")==commit,"source changed during build")
        # Each asset set is complete before exposing it for publication.
        parent=opts.out/version
        parent.mkdir(exist_ok=True)
        with tempfile.TemporaryDirectory(dir=parent) as staging:
            stage=Path(staging)
            shutil.copyfile(archive,stage/archive.name)
            for original,dest in [("sbom.spdx.json",name+".spdx.json"),("platform.json",name+".platform.json")]:
                shutil.copyfile(package/original,stage/dest)
            sums=stage/(name+".sha256")
            sums.write_text("".join(f"{sha(p)}  {p.name}\n" for p in sorted(stage.iterdir())))
            dest=parent/host
            if dest.exists():
                require({p.name:sha(p) for p in dest.iterdir()}=={p.name:sha(p) for p in stage.iterdir()},
                        "Existing local asset set differs; select a new --out directory for comparison")
            else:
                stage.rename(dest)
        print(dest)


if __name__=="__main__":
    main()
