# Contributing to RustMC

RustMC original source is licensed under [Apache-2.0](LICENSE). External contributions remain paused until a private security route and contribution process are approved. Contributions must be submitted with rights compatible with the project license. For future contributions, open a focused issue or PR describing scope, exact version if relevant, reproduction, expected behavior, tests, and provenance. Every change needs review, meaningful tests, and source/license attribution regardless of authoring tools. Avoid copying competing server source or architecture, decompiled proprietary code, and unapproved game assets. Claims of compatibility or speed need reproducible evidence. Run the commands in [development](docs/DEVELOPMENT.md); document unsupported platforms. PRs should be small enough to review and preserve existing history. See [provenance](docs/PROVENANCE.md) and [security](SECURITY.md).

## Branches and versions

- `main` is always the latest released version.
- `dev/26.3` is where work happens, named after the Minecraft version it is for.
  Pull requests go there.
- A release merges `dev/26.3` into `main` and is tagged `v<version>-mc<Minecraft version>`,
  for example `v0.1.0-mc26.3`.
- For a new Minecraft version a new `dev/<version>` branch starts from the old one.
