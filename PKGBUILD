# Maintainer: Victor Rijnoveanu
#
# Builds the working tree this file sits in, so run `makepkg -si` from the
# repository root. Uncommitted changes are included.

# shellcheck shell=bash
# shellcheck disable=SC2034,SC2154

pkgname=jenever
pkgver=0.1.0.r16.g9443d57
pkgrel=1
pkgdesc='Roblox Studio launcher for Linux'
arch=('x86_64' 'aarch64')
url='https://github.com/varappdev/jenever'
license=('MIT OR Apache-2.0' 'OFL-1.1')
depends=(
  'gcc-libs'
  'glibc'
  'hicolor-icon-theme'
  'libxkbcommon'
  'vulkan-icd-loader'
  'wayland'
  'xdg-utils'
  'xz'
)
makedepends=('cargo' 'git' 'git-lfs' 'librsvg')
optdepends=(
  'xorg-xrdb: pick up the X11 DPI when the Wayland scale is unavailable'
  'desktop-file-utils: refresh the menu cache after registering entries'
  'libx11: run under X11'
  'libxcursor: run under X11'
  'libxi: run under X11'
  'libxrandr: run under X11'
)
options=('!lto' '!debug')
source=()
sha256sums=()

pkgver() {
  cd "$startdir"
  local base
  base=$(sed -n 's/^version = "\(.*\)"/\1/p' crates/jenever/Cargo.toml | head -n1)
  printf '%s.r%s.g%s' "$base" \
    "$(git rev-list --count HEAD)" \
    "$(git rev-parse --short=7 HEAD)"
}

prepare() {
  cd "$startdir"
  # The fonts are in Git LFS; without this a clone has pointer files and
  # include_bytes! would embed those instead.
  git lfs pull
  export RUSTUP_TOOLCHAIN=stable
  cargo fetch --locked --target "$(rustc -vV | sed -n 's/host: //p')"
}

build() {
  cd "$startdir"
  export RUSTUP_TOOLCHAIN=stable
  # Keep makepkg's release build apart from the dev `target/`.
  export CARGO_TARGET_DIR="$srcdir/target"
  cargo build --frozen --release -p jenever

  local size
  for size in 16 32 48 64 128 256; do
    install -d "$srcdir/icons/${size}x${size}"
    rsvg-convert -w "$size" -h "$size" assets/icon.svg \
      -o "$srcdir/icons/${size}x${size}/$pkgname.png"
  done
}

check() {
  cd "$startdir"
  export RUSTUP_TOOLCHAIN=stable
  export CARGO_TARGET_DIR="$srcdir/target"
  cargo test --frozen --release -p jenever
}

package() {
  cd "$startdir"
  install -Dm755 "$srcdir/target/release/jenever" "$pkgdir/usr/bin/jenever"
  install -Dm644 assets/$pkgname.desktop \
    "$pkgdir/usr/share/applications/$pkgname.desktop"
  local size
  for size in 16 32 48 64 128 256; do
    install -Dm644 "$srcdir/icons/${size}x${size}/$pkgname.png" \
      "$pkgdir/usr/share/icons/hicolor/${size}x${size}/apps/$pkgname.png"
  done
  install -Dm644 assets/icon.svg \
    "$pkgdir/usr/share/icons/hicolor/scalable/apps/$pkgname.svg"
  install -Dm644 assets/icon-monochrome.svg \
    "$pkgdir/usr/share/icons/hicolor/symbolic/apps/$pkgname-symbolic.svg"
  install -Dm644 LICENSES/MIT "$pkgdir/usr/share/licenses/$pkgname/MIT"
  install -Dm644 LICENSES/Apache-2.0 "$pkgdir/usr/share/licenses/$pkgname/Apache-2.0"
  # Archivo is embedded in the binary.
  install -Dm644 crates/jenever/assets/fonts/OFL.txt "$pkgdir/usr/share/licenses/$pkgname/OFL-Archivo.txt"
  install -Dm644 README.md "$pkgdir/usr/share/doc/$pkgname/README.md"
}
