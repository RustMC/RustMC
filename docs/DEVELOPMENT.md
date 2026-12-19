# Development

Linux/Fedora is the initially tested environment. Install Git and rustup from trusted sources; `rust-toolchain.toml` pins Rust 1.98.1 with rustfmt and clippy. Other platforms are unverified. Direct libraries include `toml` for configuration parsing, `signal-hook` for Unix shutdown signals, `uuid` for a random, connection-scoped preview session ID, and `rustc-hash` for bounded generator coordinate caches; see [provenance](PROVENANCE.md) for locked licenses and review scope. Do not update dependencies or toolchain merely to hide a failing check.

From the repository root:

```sh
cargo fmt --all -- --check
cargo check --workspace --all-targets --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo build --workspace --locked
cargo doc --workspace --no-deps --locked
cargo run -p rustmc-tools --bin check_dependency_licenses --locked
cargo run -p rustmc-server --locked -- --check-config config/rustmc.example.toml
```

`--check-config` validates a TOML configuration without starting anything. `--run` starts the server from a TOML configuration with a `[server]` table; see [SERVER.md](SERVER.md). Most servers are started with `server.properties` instead; see [QUICK_START.md](QUICK_START.md).

Exit codes: `0` clean stop; `2` CLI usage; `3` configuration; `4` startup; `5` error while running.

## Continuous integration

`.github/workflows/` holds eight workflows; third-party actions are pinned to commit SHAs and run with `contents: read` except where noted.

| Workflow | Trigger | Checks |
| --- | --- | --- |
| `foundation` (`ci.yml`) | every branch push, PR, manual | format, check, dependency license gate, clippy `-D warnings`, tests, build, rustdoc on the pinned toolchain |
| `security-audit` | pushes, PRs, weekly schedule, manual | `cargo-deny check advisories bans sources` against `deny.toml`; the schedule re-tests advisories because the vulnerability database changes over time |
| `spellcheck` | pushes, PRs, manual | `typos` across the repository |
| `portability` | every branch push, PR, manual | build and test on Windows and macOS; process tests that send POSIX signals run only on Unix |
| `codeql` | `main` pushes, PRs, weekly schedule, manual | CodeQL analysis of the Rust sources and the workflow files; findings appear under Security > Code scanning (`security-events: write` is limited to this job) |
| `workflow-audit` | changes under `.github/`, manual | `zizmor` audit of the workflows for excessive permissions, template injection, credential persistence, and unpinned actions |
| `docs-links` | Markdown changes, manual | `lychee --offline` check that relative links and heading anchors in tracked Markdown resolve; external URLs are not fetched |
| `release` | `v*` tag push | builds `rustmc-server` release binaries (Linux and Windows) with SHA-256 checksums and creates a **draft** GitHub Release with the `gh` CLI; publishing the draft is a manual owner action (`contents: write` is limited to the `draft` job) |

`.github/dependabot.yml` opens weekly grouped PRs for Cargo and GitHub Actions updates.

## Preparing the official data by hand

Java 25 is required to run Mojang's
26.3 data generator. The following setup obtains the official server archive
only to prepare the **local** files a `server.toml` setup needs (`rustmc-server` started with `server.properties` does this by itself). The preparation script
checks Mojang's published SHA-1 and protocol version. The archive, generated
reports, and manifest stay outside the repository and are not RustMC source
or redistributed assets.

```sh
rustmc_preview_dir="$HOME/.cache/rustmc-preview"
mkdir -p "$rustmc_preview_dir/reports"
curl --fail --location --output "$rustmc_preview_dir/server-26.3.jar"   https://piston-data.mojang.com/v1/objects/33680f5f2ac32864d6d7cf5e56a705fdb3e05f4c/server.jar
(cd "$rustmc_preview_dir/reports" &&   java -DbundlerMainClass=net.minecraft.data.Main -jar "$rustmc_preview_dir/server-26.3.jar" --reports)
cargo run -p rustmc-tools --bin prepare_preview_registry --locked --   "$rustmc_preview_dir/server-26.3.jar"   "$rustmc_preview_dir/preview-registries.toml"   "$rustmc_preview_dir/reports/generated/reports/registries.json"
```

Then prepare the block-state and biome id table from the same reports and manifest:

```sh
cargo run -p rustmc-tools --bin prepare_chunk_registry --locked -- \
  "$rustmc_preview_dir/reports/generated/reports/blocks.json" \
  "$rustmc_preview_dir/preview-registries.toml" \
  "$rustmc_preview_dir/chunk-registry-26.3.json"
```

Keep the generated files outside Git. These three are the `registry_manifest`,
`registry_table` and (from the reports) `registries_report` inputs of
[SERVER.md](SERVER.md).

Before comparing an owner-generated 26.3 save, inspect its seed and preset:

```sh
cargo run -p rustmc-tools --bin inspect_vanilla_save --locked -- /path/to/world
```

The tool reads `level.dat` and `data/minecraft/world_gen_settings.dat` locally
and prints only comparison metadata. A world with a nondefault preset or
generation-changing packs needs its own reference data and cannot be scored as
the default preset merely because its client version matches.

Join `127.0.0.1:25565`. The server announces a maximum 32-chunk view; set the
client's render distance separately if desired. The client enters Creative for
terrain inspection, with a fly-speed value ten times the first preview value.
The landscape contains eight original, labelled surface regions. Creative
inventory, block changes, commands, entities, and saves have no server effect.
A single connection is bounded by one pending chunk batch, a 1 MiB inbound
budget during play, and a 10-minute lifetime. The bound listener does not
announce a persistent playable world. See [compatibility](COMPATIBILITY.md)
and [ADR-0013](decisions/ADR-0013.md).

## Vanilla 26.3 rule data root

The recipe (crafting, cooking, stonecutting, transmute, item repair, brewing,
and smithing), fuel, anvil, enchanting table, grindstone, enchantment, item
default component, tool rule, loot table (block, entity, chest, gameplay, and
archaeology), and static protocol ID loaders read Java 26.3 data and reports at
runtime from an operator-provisioned directory. These files are library logic
and are not wired into live play yet (aside from the opt-in local preview's
server-side creative inventory when configured with vanilla data, which is not
yet verified with a real client).

In addition to recipes, tags, loot tables, and enchantments, the data root
needs `data/minecraft/instrument`, `data/minecraft/tags/instrument`, and
`data/minecraft/tags/worldgen/**` (such as `tags/worldgen/biome`), all of
which come with extracting `data/minecraft/**`, as well as
`reports/registries.json` alongside `reports/minecraft/components/item` from
`--reports`.

To provision a local data root from your own official Java 26.3 `server.jar`
(requires Java 25 and `unzip`), extract `data/minecraft/**` from the versioned
server jar inside the bundler jar and generate reports with
`java -DbundlerMainClass=net.minecraft.data.Main -jar server.jar --reports`
into `<root>/reports`:

```sh
server_jar="/path/to/server.jar"
data_root="/path/to/vanilla-data"
tmp_dir="$(mktemp -d)"
mkdir -p "$data_root"

# 1. Extract data/minecraft/** from the versioned server jar inside the bundler jar.
unzip -p "$server_jar" META-INF/versions/26.3/server-26.3.jar > "$tmp_dir/server-26.3.jar"
unzip -q "$tmp_dir/server-26.3.jar" 'data/minecraft/*' -d "$data_root"

# 2. Generate Mojang reports and move them into <root>/reports.
(cd "$tmp_dir" && java -DbundlerMainClass=net.minecraft.data.Main -jar "$server_jar" --reports)
mv "$tmp_dir/generated/reports" "$data_root/reports"
rm -rf "$tmp_dir"
```

The data root feeds the opt-in vanilla generator. Its ignored tests read it
from `RUSTMC_VANILLA_DATA`:

```sh
RUSTMC_VANILLA_DATA="$data_root" cargo test -p rustmc-server --lib -- --ignored
```

Keep the provisioned directory outside the repository: official game data and
generated reports **must not be committed or redistributed**.
