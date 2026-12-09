# System libraries in the Linux AppImage

Observatory's AppImage (`Observatory_<version>_amd64.AppImage`) carries the system
libraries below, so that it runs on Linux systems that don't have them. They are copied
unmodified from Ubuntu 22.04 LTS ("jammy") packages when the AppImage is built, and keep
their own licences. Several are under the GNU LGPL or GPL. The `.deb` carries none of them:
it uses the libraries your system installs.

## Where to get the source

Every library comes from the Ubuntu 22.04 source package named in the first column. Get it
with `apt-get source <source package>` on Ubuntu 22.04 (with source repositories turned on),
or from https://packages.ubuntu.com/source/jammy/<source package>. Every version ever
published, older ones included, is at https://launchpad.net/ubuntu/+source/<source package>.
The exact versions in a release are listed in `system-libraries-linux.txt` on that
release's page.

## Replacing a library

Extract the AppImage with `./Observatory_<version>_amd64.AppImage --appimage-extract`,
replace the library under `squashfs-root/usr/lib/`, and start `squashfs-root/AppRun`.

## Licence texts

The full licence and copyright text of each binary package is inside the AppImage at
`usr/share/doc/<binary package>/copyright` where the packaging tool copied it, and always in
the source package's `debian/copyright`. The licence column below is a summary; where they
differ, the copyright file is what counts.

## Libraries (95 source packages)

| Source package | Binary packages | Licence |
|---|---|---|
| `at-spi2-atk` | libatk-bridge2.0-0 | LGPL-2.1-or-later |
| `at-spi2-core` | gir1.2-atspi-2.0, libatspi2.0-0 | LGPL-2.1-or-later |
| `atk1.0` | gir1.2-atk-1.0, libatk1.0-0 | LGPL-2.0-or-later |
| `avahi` | libavahi-client3, libavahi-common3 | LGPL-2.1-or-later |
| `brotli` | libbrotli1 | MIT |
| `bzip2` | libbz2-1.0 | bzip2-1.0.6 (BSD-style) |
| `cairo` | libcairo-gobject2, libcairo2 | LGPL-2.1-only OR MPL-1.1 |
| `colord` | libcolord2 | LGPL-2.1-or-later (library) |
| `cups` | libcups2 | Apache-2.0 WITH exceptions (library) |
| `dbus` | libdbus-1-3 | AFL-2.1 OR GPL-2.0-or-later |
| `dconf` | dconf-gsettings-backend | LGPL-2.1-or-later |
| `elfutils` | libdw1, libelf1 | LGPL-3.0-or-later OR GPL-2.0-or-later (libraries) |
| `enchant-2` | libenchant-2-2 | LGPL-2.1-or-later |
| `gcc-12` | libatomic1 | GPL-3.0-or-later WITH GCC-exception-3.1 (runtime library) |
| `gdk-pixbuf` | gir1.2-gdkpixbuf-2.0, libgdk-pixbuf-2.0-0, libgdk-pixbuf-2.0-dev | LGPL-2.1-or-later |
| `glib-networking` | glib-networking | LGPL-2.1-or-later |
| `glib2.0` | libglib2.0-0, libglib2.0-dev | LGPL-2.1-or-later |
| `gnutls28` | libgnutls30 | LGPL-2.1-or-later (library) |
| `gobject-introspection` | gir1.2-freedesktop, gir1.2-glib-2.0 | LGPL-2.0-or-later (library and type data) |
| `graphite2` | libgraphite2-3 | LGPL-2.1-or-later OR MPL-2.0 OR GPL-2.0-or-later |
| `gsettings-desktop-schemas` | gsettings-desktop-schemas | LGPL-2.1-or-later |
| `gst-plugins-base1.0` | libgstreamer-gl1.0-0, libgstreamer-plugins-base1.0-0 | LGPL-2.0-or-later |
| `gstreamer1.0` | libgstreamer1.0-0 | LGPL-2.0-or-later |
| `gtk+3.0` | gir1.2-gtk-3.0, libgtk-3-0, libgtk-3-common | LGPL-2.0-or-later |
| `harfbuzz` | gir1.2-harfbuzz-0.0, libharfbuzz-icu0 | MIT |
| `hyphen` | libhyphen0 | LGPL-2.1-or-later OR MPL-1.1 OR GPL-2.0-or-later |
| `icu` | libicu70 | ICU (Unicode licence) |
| `jbigkit` | libjbig0 | GPL-2.0-or-later |
| `json-glib` | gir1.2-json-1.0 | LGPL-2.1-or-later |
| `keyutils` | libkeyutils1 | LGPL-2.0-or-later (library) |
| `krb5` | libgssapi-krb5-2, libk5crypto3, libkrb5-3, libkrb5support0 | MIT (the krb5 licence) |
| `lcms2` | liblcms2-2 | MIT |
| `libbsd` | libbsd0 | BSD-3-Clause and other permissive licences |
| `libcap2` | libcap2 | BSD-3-Clause OR GPL-2.0-only |
| `libdatrie` | libdatrie1 | LGPL-2.1-or-later |
| `libdazzle` | gir1.2-dazzle-1.0 | GPL-3.0-or-later |
| `libdeflate` | libdeflate0 | MIT |
| `libepoxy` | libepoxy0 | MIT |
| `libevdev` | libevdev2 | MIT |
| `libffi` | libffi8 | MIT |
| `libgcrypt20` | libgcrypt20 | LGPL-2.1-or-later (library) |
| `libgudev` | libgudev-1.0-0 | LGPL-2.1-or-later |
| `libidn2` | libidn2-0 | LGPL-3.0-or-later OR GPL-2.0-or-later (library) |
| `libjpeg-turbo` | libjpeg-turbo8 | IJG AND BSD-3-Clause AND Zlib |
| `libmanette` | libmanette-0.2-0 | LGPL-2.1-or-later |
| `libmd` | libmd0 | BSD-3-Clause, BSD-2-Clause, ISC and public domain |
| `libpng1.6` | libpng16-16 | libpng-2.0 |
| `libproxy` | libproxy1v5 | LGPL-2.1-or-later |
| `libpsl` | libpsl5 | MIT |
| `librsvg` | gir1.2-rsvg-2.0, librsvg2-2, librsvg2-common, librsvg2-dev | LGPL-2.1-or-later |
| `libseccomp` | libseccomp2 | LGPL-2.1-only |
| `libsecret` | gir1.2-secret-1, libsecret-1-0 | LGPL-2.1-or-later |
| `libselinux` | libselinux1 | public domain |
| `libsoup3` | gir1.2-soup-3.0, libsoup-3.0-0 | LGPL-2.0-or-later |
| `libtasn1-6` | libtasn1-6 | LGPL-2.1-or-later (library) |
| `libthai` | libthai0 | LGPL-2.1-or-later |
| `libunistring` | libunistring2 | LGPL-3.0-or-later OR GPL-2.0-or-later |
| `libunwind` | libunwind8 | MIT |
| `libwebp` | libwebp7, libwebpdemux2, libwebpmux3 | BSD-3-Clause |
| `libwmf` | libwmf-dev | LGPL-2.0-or-later |
| `libxau` | libxau6 | MIT (X11 style) |
| `libxcb` | libxcb-randr0, libxcb-render0, libxcb-shm0 | MIT (X11 style) |
| `libxcomposite` | libxcomposite1 | MIT (X11 style) |
| `libxcursor` | libxcursor1 | MIT (X11 style) |
| `libxdamage` | libxdamage1 | MIT (X11 style) |
| `libxdmcp` | libxdmcp6 | MIT (X11 style) |
| `libxext` | libxext6 | MIT (X11 style) |
| `libxfixes` | libxfixes3 | MIT (X11 style) |
| `libxi` | libxi6 | MIT (X11 style) |
| `libxinerama` | libxinerama1 | MIT (X11 style) |
| `libxkbcommon` | libxkbcommon0 | MIT (X11 style) |
| `libxml2` | libxml2 | MIT |
| `libxrandr` | libxrandr2 | MIT (X11 style) |
| `libxrender` | libxrender1 | MIT (X11 style) |
| `libxslt` | libxslt1.1 | MIT |
| `libzstd` | libzstd1 | BSD-3-Clause OR GPL-2.0-only |
| `lz4` | liblz4-1 | BSD-2-Clause (library) |
| `nettle` | libhogweed6, libnettle8 | LGPL-3.0-or-later OR GPL-2.0-or-later |
| `nghttp2` | libnghttp2-14 | MIT |
| `openssl` | libssl3 | Apache-2.0 |
| `orc` | liborc-0.4-0 | BSD-2-Clause |
| `p11-kit` | libp11-kit0 | BSD-3-Clause |
| `pango1.0` | gir1.2-pango-1.0, libpango-1.0-0, libpango1.0-dev, libpangocairo-1.0-0, libpangoft2-1.0-0 | LGPL-2.0-or-later |
| `pcre2` | libpcre2-8-0 | BSD-3-Clause |
| `pcre3` | libpcre3 | BSD-3-Clause |
| `pixman` | libpixman-1-0 | MIT |
| `policykit-1` | gir1.2-polkit-1.0 | LGPL-2.0-or-later (library and type data) |
| `sqlite3` | libsqlite3-0 | public domain |
| `systemd` | libsystemd0, libudev1 | LGPL-2.1-or-later (libraries) |
| `tiff` | libtiff5 | libtiff (BSD-style) |
| `util-linux` | libblkid1, libmount1 | LGPL-2.1-or-later (libblkid, libmount) |
| `wayland` | libwayland-cursor0, libwayland-egl1, libwayland-server0 | MIT |
| `webkit2gtk` | libjavascriptcoregtk-4.1-0, libwebkit2gtk-4.1-0 | LGPL-2.0-or-later AND BSD-2-Clause |
| `woff2` | libwoff1 | MIT |
| `xz-utils` | liblzma5 | public domain (liblzma) |

## The packaging tools' own files

- The AppImage runtime (the start of the AppImage file) and `AppRun`: from AppImageKit /
  linuxdeploy, MIT.
- `apprun-hooks/linuxdeploy-plugin-gtk.sh`: from linuxdeploy-plugin-gtk, MIT.
- The module caches (`*.cache`) and `gschemas.compiled` are generated from the libraries
  above when the AppImage is built.

Generated by `scripts/linux-system-libraries.py` from the AppImage CI builds; the licences
come from the table in that script. Do not edit by hand.
