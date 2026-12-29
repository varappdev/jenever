# Jevever

Roblox studio launcher for Linux, leveraging [gin](https://github.com/varappdev/gin)

## Flatpak

`flatpak/` holds the Flatpak package. To build it from the working tree and install it for your
user, with the [Flathub](https://flathub.org/setup) remote set up for your user:

```sh
git lfs pull
flatpak install --user flathub org.flatpak.Builder
cd flatpak
flatpak run org.flatpak.Builder --user --install --force-clean \
  --install-deps-from=flathub --repo=repo build io.github.varappdev.jenever.yml
flatpak run io.github.varappdev.jenever
```

For a single file to install elsewhere, run this afterwards:

```sh
flatpak build-bundle repo jenever.flatpak io.github.varappdev.jenever \
  --runtime-repo=https://flathub.org/repo/flathub.flatpakrepo
```

The build is offline, so `flatpak/cargo-sources.json` lists every crate. Regenerate it whenever
`Cargo.lock` changes, with `flatpak-cargo-generator.py` from
[flatpak-builder-tools](https://github.com/flatpak/flatpak-builder-tools/tree/master/cargo):

```sh
uv run --no-project --with aiohttp --with tomlkit \
  flatpak-cargo-generator.py Cargo.lock -o flatpak/cargo-sources.json
```

How it differs from a native install:

- Settings, Gin builds and the prefix live in `~/.var/app/io.github.varappdev.jenever`, apart from
  a native install's.
- Studio sees only your Documents and Pictures folders. Give it others with
  `flatpak override --user --filesystem=~/Games io.github.varappdev.jenever`; a Wine build of your
  own needs the same.
- The package itself brings Studio's menu entry and link handler, so the entry has Jenever's icon.
  If a native Jenever registered its own handler before, choose the Flatpak with
  `xdg-mime default io.github.varappdev.jenever.Studio.desktop x-scheme-handler/roblox-studio
  x-scheme-handler/roblox-studio-auth`.
- MCP servers have to be added to AI assistants by hand; `flatpak run io.github.varappdev.jenever
  mcp config` prints the settings.

## License

Licensed under either of

 * Apache License, Version 2.0
   ([Apache-2.0](LICENSES/Apache-2.0) or http://www.apache.org/licenses/LICENSE-2.0)
 * MIT license
   ([MIT](LICENSES/MIT) or http://opensource.org/licenses/MIT)

at your option.

## Contribution

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in the work by you, as defined in the Apache-2.0 license, shall be
dual licensed as above, without any additional terms or conditions.
