# Contributing to RustMC

Help is welcome: bug reports, testing, documentation and code. You do not need
to know the whole project to start.

## Ways to help

- **Report a problem.** [Open an issue](https://github.com/RustMC/RustMC/issues/new/choose)
  and say what you did, what happened and what the official server does.
- **Test.** Join with the normal client and compare with the official server.
- **Write code.** Pick an [open issue](https://github.com/RustMC/RustMC/issues),
  or open one first for anything larger than a small fix, so nobody does the
  same work twice. Comment on the issue when you start.

Questions? Ask on [Discord](https://discord.gg/8h6gsAFHTP).

Security problems are the exception: report them privately, as described in
[SECURITY.md](SECURITY.md).

## Set up

You need [Rust](https://rustup.rs); the right version installs itself.

```sh
git clone https://github.com/RustMC/RustMC
cd RustMC
git switch dev/26.3
cargo test --workspace --locked
```

[DEVELOPMENT.md](docs/DEVELOPMENT.md) explains the rest.

## Send a change

1. Fork the repository and make a branch from `dev/26.3`.
2. Keep it to one topic and add tests for what changes.
3. Run the checks that CI runs:

   ```sh
   cargo fmt --all --check
   cargo clippy --workspace --all-targets --locked -- -D warnings
   cargo test --workspace --locked
   ```

4. Open a pull request to `dev/26.3`. Say what changed, how you tested it and
   where your facts about Minecraft come from.

Every change is reviewed before it is merged.

## Using AI tools

You may use AI tools, including agents that write code and open pull requests.

- If an AI agent writes a pull request or its title, the title starts with 🤖,
  for example `🤖 fix(chunks): send banner patterns`.
- If AI only helped you, say so in the description.
- The same rules apply to the work: you have read it, tested it and can explain it.

## Rules

- **Do not copy code** from other Minecraft servers, and do not decompile
  Mojang's. Use public documentation, the official data reports, and what you
  can observe in the game. [PROVENANCE.md](docs/PROVENANCE.md) records the sources.
- **Do not add Minecraft's files**, such as textures, sounds, data or the server.
- **Claims need evidence.** If you say something is faster or matches the
  official game, show how you measured it. A claim like "214 of 214 match" names
  the command that checks it, the version it ran on and where the data is from.
- **Say why the code is there.** Every source file starts with a `//!` comment:
  what it does, `Why:` it exists, `Done:` what it covers and, for facts about
  Minecraft, `Sources:`. What is planned or missing stands there as `TODO:`.
- **Keep the pages true.** A change that players or operators notice updates the
  [changelog](CHANGELOG.md), [Where RustMC is now](docs/STAGE.md) and, if it was
  compared with the official server, [the parity page](docs/PARITY.md). New
  measurements get a page in `docs/provenance`.
- **You understand what you send** and have the right to share it.

Your contribution is licensed under [Apache 2.0](LICENSE), like the rest of
RustMC. Everyone here follows the [code of conduct](CODE_OF_CONDUCT.md).

## Branches and versions

- `main` is always the latest released version.
- `dev/26.3` is where work happens, named after the Minecraft version it is for.
- A release merges `dev/26.3` into `main` and is tagged
  `v<version>-mc<Minecraft version>`, for example `v0.1.0-mc26.3`.
- For a new Minecraft version a new `dev/<version>` branch starts from the old one.
