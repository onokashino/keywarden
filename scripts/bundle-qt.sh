#!/bin/sh
# Make a self-contained folder with the Qt windows: the program, the Qt libraries, plugins and
# QML modules it needs. The result runs on a system without Qt installed.
#   bundle-qt.sh <build dir with keywarden-qt> <output dir>
# Output: <out>/keywarden-qt (launcher script) and <out>/keywarden-qt.d/ (everything else).
# Needs Qt's qmlimportscanner and ldd. System libraries that every desktop has (glibc, OpenGL,
# Wayland, X11, fontconfig, freetype, glib, dbus) are not copied. Build on the oldest system you
# want to support: the bundle needs a C library at least as new as the one it was built with.
set -eu
BUILD=$1
OUT=$2
# qmake6 comes with Qt itself; QUERY lets a build point at another Qt
QUERY=${QUERY:-qmake6}
ROOT=$(cd "$(dirname "$0")/.." && pwd)
QT_PLUGINS=$("$QUERY" -query QT_INSTALL_PLUGINS)
QT_QML=$("$QUERY" -query QT_INSTALL_QML)
SCANNER=$("$QUERY" -query QT_INSTALL_LIBEXECS)/qmlimportscanner
D=$OUT/keywarden-qt.d
rm -rf "$D" "$OUT/keywarden-qt"
mkdir -p "$D/lib" "$D/plugins" "$D/qml"
cp "$BUILD/keywarden-qt" "$D/keywarden-qt"

# QML modules the windows import, found by Qt's own scanner
"$SCANNER" -rootPath "$ROOT/qt/qml" -importPath "$QT_QML" |
  sed -n 's/^ *"path": "\(.*\)",\{0,1\}$/\1/p' | sort -u | while read -r module; do
    case $module in "$QT_QML"/*) ;; *) continue ;; esac
    target=$D/qml/${module#"$QT_QML"/}
    mkdir -p "$target"
    # without the contents of nested modules: the scanner lists those separately
    find "$module" -maxdepth 1 -type f -exec cp {} "$target/" \;
  done

# plugins: Wayland and X11 platforms, Wayland shells (xdg and layer-shell), image formats, file dialogs
mkdir -p "$D/plugins/platforms"
cp "$QT_PLUGINS"/platforms/libqwayland*.so "$QT_PLUGINS"/platforms/libqxcb.so \
  "$QT_PLUGINS"/platforms/libqoffscreen.so "$D/plugins/platforms/"
# only the portal theme (native file dialogs): the GTK one would pull in all of GTK
mkdir -p "$D/plugins/platformthemes"
cp "$QT_PLUGINS"/platformthemes/libqxdgdesktopportal.so "$D/plugins/platformthemes/"
# the windows use the Basic style only
for style in Imagine Material Universal Fusion FluentWinUI3; do
  rm -rf "$D/qml/QtQuick/Controls/$style"
done
for group in wayland-shell-integration wayland-graphics-integration-client \
  wayland-decoration-client xcbglintegrations imageformats iconengines; do
  [ -d "$QT_PLUGINS/$group" ] && cp -r "$QT_PLUGINS/$group" "$D/plugins/"
done

# libraries: everything the program, the plugins and the QML modules link to, except the base of
# any desktop system (C library, graphics drivers, Wayland, X11, fonts, glib, dbus, systemd)
# the copies no longer sit next to Qt's libraries, so ldd is told where Qt keeps them
QT_LIBS=$("$QUERY" -query QT_INSTALL_LIBS)
find "$D" -type f \( -name '*.so' -o -name 'keywarden-qt' \) -exec env LD_LIBRARY_PATH="$QT_LIBS" ldd {} + 2>/dev/null |
  sed -n 's/^[[:space:]]*\(lib[^ ]*\) => \(\/[^ ]*\) .*$/\1 \2/p' | sort -u |
  while read -r name path; do
    case $name in
      libc.so*|libm.so*|libdl.so*|librt.so*|libpthread.so*|libresolv.so*|libgcc_s.so*|libstdc++.so*) ;;
      # libxcb itself is on every desktop, its helper libraries (cursor, icccm, image) are not
      libGL*|libEGL*|libOpenGL*|libdrm*|libgbm*|libvulkan*|libwayland-*|libX*|libxcb.so*|libxkbcommon.so*) ;;
      libfontconfig*|libfreetype*|libharfbuzz*|libglib-*|libgobject-*|libgio-*|libgmodule-*) ;;
      libdbus-*|libsystemd*|libudev*|libz.so*|libexpat*|libffi*|libcap.so*|libmount*|libblkid*) ;;
      *) cp -L "$path" "$D/lib/$name" ;;
    esac
  done

# nothing of Qt may be left to the target system: a library missed here is a window that does not open
missing=$(find "$D" -type f \( -name '*.so' -o -name 'keywarden-qt' \) -exec env LD_LIBRARY_PATH="$D/lib" ldd {} + 2>/dev/null |
  sed -n 's/^[[:space:]]*\(lib[^ ]*\) => not found$/\1/p' | sort -u)
[ -z "$missing" ] || { echo "not in the bundle: $missing" >&2; exit 1; }

printf '[Paths]\nPrefix = .\nPlugins = plugins\nQmlImports = qml\n' > "$D/qt.conf"
cat > "$OUT/keywarden-qt" <<'SH'
#!/bin/sh
# Keywarden windows with their own copy of Qt (see keywarden-qt.d next to this script)
here=$(dirname "$(readlink -f "$0")")
export LD_LIBRARY_PATH="$here/keywarden-qt.d/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
exec "$here/keywarden-qt.d/keywarden-qt" "$@"
SH
chmod +x "$OUT/keywarden-qt"
du -sh "$D" | sed 's/^/bundle: /'
