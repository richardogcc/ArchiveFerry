"""Publish checked host packages. Never replace an existing release asset."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import tarfile
from package import output, require, sha


REPO = "richardogcc/ArchiveFerry"


def gh(*args):
    subprocess.run(["gh",*args],check=True)


def remote_release(tag):
    # A successful listing distinguishes an absent release from lost access.
    entries=json.loads(output("gh","release","list","--limit","1000","--repo",REPO,"--json","tagName"))
    if not any(r["tagName"]==tag for r in entries):
        return None
    release_id=output("gh","release","view",tag,"--repo",REPO,"--json","databaseId","--jq",".databaseId")
    return json.loads(output("gh","api",f"repos/{REPO}/releases/{release_id}"))


def run(version):
    require(not output("git","status","--porcelain"),"Working tree must be clean")
    meta=json.loads(output("cargo","metadata","--locked","--format-version","1","--no-deps"))
    require(all(p["version"]==version for p in meta["packages"]),"Version differs from workspace")
    require("-" in version,"Stable releases require additional acceptance gates")
    commit=output("git","rev-parse","HEAD")
    require(output("gh","api",f"repos/{REPO}/git/ref/heads/main","--jq",".object.sha")==commit,"Remote main differs")
    require(output("git","remote","get-url","--push","origin").removesuffix(".git") in
            {f"https://github.com/{REPO}",f"git@github.com:{REPO}"},"Unexpected push remote")
    tag="v"+version
    files={}
    for folder in sorted((Path("dist")/version).iterdir()):
        require(folder.is_dir(),"Unexpected file in dist")
        name=f"archiveferry-{version}-{folder.name}"
        expected={name+ext for ext in (".tar.gz",".platform.json",".spdx.json",".sha256")}
        require({f.name for f in folder.iterdir()}==expected,"Incomplete package directory")
        subprocess.run(["pyspdxtools","-i",str(folder/(name+".spdx.json"))],check=True)
        manifest=json.loads((folder/(name+".platform.json")).read_text())
        require((manifest["commit"],manifest["version"],manifest["target"])==(commit,version,folder.name),"Manifest mismatch")
        with tarfile.open(folder/(name+".tar.gz")) as archive:
            binary=archive.extractfile(f"{name}/archiveferry")
            require(hashlib.file_digest(binary,"sha256").hexdigest()==manifest["binary_sha256"],"Binary digest mismatch")
            for inner,ext in [("platform.json",".platform.json"),("sbom.spdx.json",".spdx.json")]:
                require(archive.extractfile(f"{name}/{inner}").read()==(folder/(name+ext)).read_bytes(),"Manifest or SBOM mismatch")
        listed={}
        for line in (folder/(name+".sha256")).read_text().splitlines():
            digest,filename=line.split("  ",1)
            listed[filename]=digest
        require(listed=={f:sha(folder/f) for f in expected if not f.endswith(".sha256")},"Checksum list mismatch")
        files.update({f:folder/f for f in expected})
    require(files,"No validated packages")
    notes=Path("docs/releases")/(tag+".md")
    require(notes.is_file(),"Missing version-specific release notes")
    remote=output("git","ls-remote","--tags","origin","refs/tags/"+tag)
    require(not remote or remote.split()[0]==commit,"Remote tag already names another commit")
    local=subprocess.run(["git","rev-parse","--verify","-q",f"refs/tags/{tag}"],capture_output=True,text=True)
    require(local.returncode in (0,1),"Cannot inspect local tag")
    if local.returncode==0:
        require(local.stdout.strip()==commit,"Local tag differs")
    else:
        subprocess.run(["git","tag",tag,commit],check=True)
    subprocess.run(["git","push","origin","refs/tags/"+tag],check=True)
    release=remote_release(tag)
    if release is None:
        gh("release","create",tag,"--repo",REPO,"--verify-tag","--draft","--prerelease","--title",f"ArchiveFerry {version}","--notes-file",str(notes))
        release=remote_release(tag)
    require(release is not None,"Cannot read draft release")
    for asset in release["assets"]:
        f=files.get(asset["name"])
        require(f is not None and asset.get("digest")=="sha256:"+sha(f),"Existing remote asset differs")
    uploaded={a["name"] for a in release["assets"]}
    missing=sorted(files.keys()-uploaded)
    require(release["draft"] or not missing,"Published release is immutable")
    for name in missing:
        gh("release","upload",tag,str(files[name]),"--repo",REPO)
    release=remote_release(tag)
    require({a["name"]:a["digest"] for a in release["assets"]}=={n:"sha256:"+sha(p) for n,p in files.items()},"Remote digest verification failed")
    if release["draft"]:
        gh("release","edit",tag,"--repo",REPO,"--draft=false","--prerelease")
    print(remote_release(tag)["html_url"])


if __name__=="__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("version")
    run(parser.parse_args().version)
