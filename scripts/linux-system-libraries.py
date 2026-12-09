#!/usr/bin/env python3
"""The system libraries Observatory's AppImage carries, their licences and their source (S9).

Runs in CI's Linux job, on the Ubuntu 22.04 runner that built the AppImage, after the build:

    python3 -I scripts/linux-system-libraries.py <AppImage> \
        --notice THIRD-PARTY-SYSTEM-LIBRARIES-linux.md \
        --versions-out target/release/bundle/system-libraries-linux.txt

It extracts the AppImage (`--appimage-extract`, into a temporary folder), finds the installed
Ubuntu package each file came from (dpkg's file lists; the packaging tool copies them from this
system), and that package's source package. From those and the licence table below it writes
the notice, THIRD-PARTY-SYSTEM-LIBRARIES-linux.md (shipped inside the packages as
THIRD-PARTY-SYSTEM-LIBRARIES.md, see tauri.linux.conf.json), and compares it with the committed
one: any difference (a library added or gone, a source package without a licence in the table)
fails, and the log shows the new text. With --write it writes the notice instead.

--versions-out writes the exact package versions of this build, for the release page (the
notice itself names no versions, so Ubuntu's security updates don't change it).

Exit 0 = the notice is up to date; 1 = out of date or a file whose package can't be told.
"""

import argparse
import difflib
import os
import subprocess
import sys
import tempfile

# The licence of the files each source package contributes, as its debian/copyright states it.
# Where a package has several, its copyright file (inside the AppImage at
# usr/share/doc/<binary package>/copyright, and in the source package) is authoritative.
LICENCES = {
    "at-spi2-atk": "LGPL-2.1-or-later",
    "at-spi2-core": "LGPL-2.1-or-later",
    "atk1.0": "LGPL-2.0-or-later",
    "avahi": "LGPL-2.1-or-later",
    "brotli": "MIT",
    "bzip2": "bzip2-1.0.6 (BSD-style)",
    "cairo": "LGPL-2.1-only OR MPL-1.1",
    "colord": "LGPL-2.1-or-later (library)",
    "cups": "Apache-2.0 WITH exceptions (library)",
    "dbus": "AFL-2.1 OR GPL-2.0-or-later",
    "dconf": "LGPL-2.1-or-later",
    "elfutils": "LGPL-3.0-or-later OR GPL-2.0-or-later (libraries)",
    "enchant-2": "LGPL-2.1-or-later",
    "gcc-12": "GPL-3.0-or-later WITH GCC-exception-3.1 (runtime library)",
    "gdk-pixbuf": "LGPL-2.1-or-later",
    "glib-networking": "LGPL-2.1-or-later",
    "glib2.0": "LGPL-2.1-or-later",
    "gnutls28": "LGPL-2.1-or-later (library)",
    "gobject-introspection": "LGPL-2.0-or-later (library and type data)",
    "graphite2": "LGPL-2.1-or-later OR MPL-2.0 OR GPL-2.0-or-later",
    "gsettings-desktop-schemas": "LGPL-2.1-or-later",
    "gst-plugins-base1.0": "LGPL-2.0-or-later",
    "gstreamer1.0": "LGPL-2.0-or-later",
    "gtk+3.0": "LGPL-2.0-or-later",
    "harfbuzz": "MIT",
    "hyphen": "LGPL-2.1-or-later OR MPL-1.1 OR GPL-2.0-or-later",
    "icu": "ICU (Unicode licence)",
    "jbigkit": "GPL-2.0-or-later",
    "json-glib": "LGPL-2.1-or-later",
    "keyutils": "LGPL-2.0-or-later (library)",
    "krb5": "MIT (the krb5 licence)",
    "lcms2": "MIT",
    "libbsd": "BSD-3-Clause and other permissive licences",
    "libcap2": "BSD-3-Clause OR GPL-2.0-only",
    "libdatrie": "LGPL-2.1-or-later",
    "libdazzle": "GPL-3.0-or-later",
    "libdeflate": "MIT",
    "libepoxy": "MIT",
    "libevdev": "MIT",
    "libffi": "MIT",
    "libgcrypt20": "LGPL-2.1-or-later (library)",
    "libgudev": "LGPL-2.1-or-later",
    "libidn2": "LGPL-3.0-or-later OR GPL-2.0-or-later (library)",
    "libjpeg-turbo": "IJG AND BSD-3-Clause AND Zlib",
    "libmanette": "LGPL-2.1-or-later",
    "libmd": "BSD-3-Clause, BSD-2-Clause, ISC and public domain",
    "libpng1.6": "libpng-2.0",
    "libproxy": "LGPL-2.1-or-later",
    "libpsl": "MIT",
    "librsvg": "LGPL-2.1-or-later",
    "libseccomp": "LGPL-2.1-only",
    "libsecret": "LGPL-2.1-or-later",
    "libselinux": "public domain",
    "libsoup3": "LGPL-2.0-or-later",
    "libtasn1-6": "LGPL-2.1-or-later (library)",
    "libthai": "LGPL-2.1-or-later",
    "libunistring": "LGPL-3.0-or-later OR GPL-2.0-or-later",
    "libunwind": "MIT",
    "libwebp": "BSD-3-Clause",
    "libwmf": "LGPL-2.0-or-later",
    "libxau": "MIT (X11 style)",
    "libxcb": "MIT (X11 style)",
    "libxcomposite": "MIT (X11 style)",
    "libxcursor": "MIT (X11 style)",
    "libxdamage": "MIT (X11 style)",
    "libxdmcp": "MIT (X11 style)",
    "libxext": "MIT (X11 style)",
    "libxfixes": "MIT (X11 style)",
    "libxi": "MIT (X11 style)",
    "libxinerama": "MIT (X11 style)",
    "libxkbcommon": "MIT (X11 style)",
    "libxml2": "MIT",
    "libxrandr": "MIT (X11 style)",
    "libxrender": "MIT (X11 style)",
    "libxslt": "MIT",
    "libzstd": "BSD-3-Clause OR GPL-2.0-only",
    "lz4": "BSD-2-Clause (library)",
    "nettle": "LGPL-3.0-or-later OR GPL-2.0-or-later",
    "nghttp2": "MIT",
    "openssl": "Apache-2.0",
    "orc": "BSD-2-Clause",
    "p11-kit": "BSD-3-Clause",
    "pango1.0": "LGPL-2.0-or-later",
    "pcre2": "BSD-3-Clause",
    "pcre3": "BSD-3-Clause",
    "pixman": "MIT",
    "policykit-1": "LGPL-2.0-or-later (library and type data)",
    "sqlite3": "public domain",
    "systemd": "LGPL-2.1-or-later (libraries)",
    "tiff": "libtiff (BSD-style)",
    "util-linux": "LGPL-2.1-or-later (libblkid, libmount)",
    "wayland": "MIT",
    "webkit2gtk": "LGPL-2.0-or-later AND BSD-2-Clause",
    "woff2": "MIT",
    "xz-utils": "public domain (liblzma)",
}

# Observatory's own files, and what the packaging tools add or generate (named in the notice's
# last section), are not from a system package.
OWN_FILES = ("usr/bin/observatory-app", "usr/share/applications/Observatory.desktop")
OWN_PREFIXES = ("usr/lib/Observatory/",)
GENERATED = ("gschemas.compiled",)  # and every *.cache: the module caches the tool writes
SKIP_SEGMENTS = {"usr", "lib", "lib64", "x86_64-linux-gnu"}


def is_own(rel):
    if rel in OWN_FILES or rel.startswith(OWN_PREFIXES):
        return True
    parts = rel.split("/")
    # usr/share/icons/hicolor/<size>/apps/observatory-app.png
    if rel.startswith("usr/share/icons/") and parts[-1] == "observatory-app.png":
        return True
    return parts[-1] in GENERATED or parts[-1].endswith(".cache")


def norm(path):
    return "/".join(p for p in path.strip("/").split("/") if p and p not in SKIP_SEGMENTS)


def dpkg_index():
    """basename -> [(binary package, path)] from dpkg's lists of installed files."""
    index = {}
    info = "/var/lib/dpkg/info"
    for name in sorted(os.listdir(info)):
        if not name.endswith(".list"):
            continue
        pkg = name[: -len(".list")].split(":")[0]
        with open(os.path.join(info, name), encoding="utf-8", errors="replace") as f:
            for line in f:
                path = line.rstrip("\n")
                if path:
                    index.setdefault(os.path.basename(path), []).append((pkg, path))
    return index


def package_of(rel, index):
    """The binary package a file in the AppImage came from, or None with the candidates."""
    parts = rel.split("/")
    if len(parts) == 5 and rel.startswith("usr/share/doc/") and parts[-1] == "copyright":
        return parts[3], []
    candidates = index.get(parts[-1], [])
    exact = {pkg for pkg, path in candidates if norm(path) == norm(rel)}
    if len(exact) == 1:
        return exact.pop(), candidates
    loose = {pkg for pkg, _ in candidates}
    if not exact and len(loose) == 1:
        return loose.pop(), candidates
    return None, candidates


def query(packages):
    """binary package -> (source package, source version, binary version)."""
    out = subprocess.run(
        ["dpkg-query", "-W", "-f", "${Package}\t${source:Package}\t${source:Version}\t${Version}\n"]
        + sorted(packages),
        check=True,
        capture_output=True,
        text=True,
    ).stdout
    found = {}
    for line in out.splitlines():
        pkg, src, src_ver, ver = line.split("\t")
        found[pkg] = (src or pkg, src_ver or ver, ver)
    return found


def notice_text(sources):
    lines = [
        "# System libraries in the Linux AppImage",
        "",
        "Observatory's AppImage (`Observatory_<version>_amd64.AppImage`) carries the system",
        "libraries below, so that it runs on Linux systems that don't have them. They are copied",
        "unmodified from Ubuntu 22.04 LTS (\"jammy\") packages when the AppImage is built, and keep",
        "their own licences. Several are under the GNU LGPL or GPL. The `.deb` carries none of them:",
        "it uses the libraries your system installs.",
        "",
        "## Where to get the source",
        "",
        "Every library comes from the Ubuntu 22.04 source package named in the first column. Get it",
        "with `apt-get source <source package>` on Ubuntu 22.04 (with source repositories turned on),",
        "or from https://packages.ubuntu.com/source/jammy/<source package>. Every version ever",
        "published, older ones included, is at https://launchpad.net/ubuntu/+source/<source package>.",
        "The exact versions in a release are listed in `system-libraries-linux.txt` on that",
        "release's page.",
        "",
        "## Replacing a library",
        "",
        "Extract the AppImage with `./Observatory_<version>_amd64.AppImage --appimage-extract`,",
        "replace the library under `squashfs-root/usr/lib/`, and start `squashfs-root/AppRun`.",
        "",
        "## Licence texts",
        "",
        "The full licence and copyright text of each binary package is inside the AppImage at",
        "`usr/share/doc/<binary package>/copyright` where the packaging tool copied it, and always in",
        "the source package's `debian/copyright`. The licence column below is a summary; where they",
        "differ, the copyright file is what counts.",
        "",
        f"## Libraries ({len(sources)} source packages)",
        "",
        "| Source package | Binary packages | Licence |",
        "|---|---|---|",
    ]
    for src in sorted(sources):
        bins = ", ".join(sorted(sources[src]))
        lines.append(f"| `{src}` | {bins} | {LICENCES.get(src, 'MISSING')} |")
    lines += [
        "",
        "## The packaging tools' own files",
        "",
        "- The AppImage runtime (the start of the AppImage file) and `AppRun`: from AppImageKit /",
        "  linuxdeploy, MIT.",
        "- `apprun-hooks/linuxdeploy-plugin-gtk.sh`: from linuxdeploy-plugin-gtk, MIT.",
        "- The module caches (`*.cache`) and `gschemas.compiled` are generated from the libraries",
        "  above when the AppImage is built.",
        "",
        "Generated by `scripts/linux-system-libraries.py` from the AppImage CI builds; the licences",
        "come from the table in that script. Do not edit by hand.",
        "",
    ]
    return "\n".join(lines)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("appimage")
    ap.add_argument("--notice", required=True)
    ap.add_argument("--versions-out")
    ap.add_argument("--write", action="store_true")
    args = ap.parse_args()

    appimage = os.path.realpath(args.appimage)
    index = dpkg_index()
    files, unknown = {}, []
    with tempfile.TemporaryDirectory() as work:
        subprocess.run(
            [appimage, "--appimage-extract"], cwd=work, check=True, stdout=subprocess.DEVNULL
        )
        root = os.path.join(work, "squashfs-root")
        for dirpath, dirnames, filenames in os.walk(root):
            dirnames.sort()
            for name in sorted(filenames):
                rel = os.path.relpath(os.path.join(dirpath, name), root).replace(os.sep, "/")
                if not rel.startswith("usr/") or is_own(rel):
                    continue
                pkg, candidates = package_of(rel, index)
                if pkg is None:
                    unknown.append((rel, sorted({p for p, _ in candidates})))
                else:
                    files.setdefault(pkg, []).append(rel)

    failed = False
    for rel, cands in unknown:
        print(f"no single package for {rel} (candidates: {', '.join(cands) or 'none'})")
        failed = True
    found = query(files)
    sources, versions = {}, []
    for pkg in sorted(files):
        if pkg not in found:
            print(f"{pkg} is not an installed package")
            failed = True
            continue
        src, src_ver, ver = found[pkg]
        sources.setdefault(src, set()).add(pkg)
        versions.append(f"{src}\t{src_ver}\t{pkg}\t{ver}")
        for rel in files[pkg]:
            print(f"  {src:28} {pkg:34} {rel}")
    for src in sorted(sources):
        if src not in LICENCES:
            print(f"no licence for source package {src}: add it to LICENCES in this script")
            failed = True

    if args.versions_out:
        with open(args.versions_out, "w", encoding="utf-8", newline="\n") as f:
            f.write(
                "# The system libraries in Observatory's AppImage: Ubuntu 22.04 source package,\n"
                "# its version, binary package, its version. Source: apt-get source <package>=<version>\n"
                "# or https://launchpad.net/ubuntu/+source/<package>/<version>\n"
            )
            f.write("\n".join(versions) + "\n")

    text = notice_text(sources)
    if args.write:
        with open(args.notice, "w", encoding="utf-8", newline="\n") as f:
            f.write(text)
        print(f"wrote {args.notice}")
    else:
        try:
            with open(args.notice, encoding="utf-8") as f:
                current = f.read()
        except FileNotFoundError:
            current = ""
        if current != text:
            print(f"out of date: {args.notice}. The difference (- committed, + this AppImage):")
            sys.stdout.writelines(
                difflib.unified_diff(
                    current.splitlines(True), text.splitlines(True), "committed", "generated"
                )
            )
            failed = True
        else:
            print(f"up to date: {args.notice}")
    print(f"{sum(len(v) for v in files.values())} files from {len(files)} packages, {len(sources)} source packages")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
