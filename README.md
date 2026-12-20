<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="web/src/components/mariner-logo/logo.svg">
    <img src="web/src/components/mariner-logo/logo-light.svg" width="96" alt="Port Light, the Mariner lighthouse">
  </picture>
</p>
<h1 align="center">Mariner Server</h1>

<p align="center"><strong>Your media. Your server. Your rules, forever.</strong></p>
<p align="center"><a href="https://github.com/mariner-hq">Mariner</a> · <a href="https://github.com/mariner-hq/mariner-docs">Documentation</a> · <a href="https://github.com/mariner-hq/mariner/releases">Releases</a> · <a href="https://github.com/mariner-hq/mariner-docs/blob/main/docs/roadmap.md">Roadmap</a></p>

A self-hosted media server written in Rust, with an integrated web application for browsing, managing and streaming your personal collection.

Deploy it with Docker or run it as a standalone executable. Mariner uses SQLite, works with your existing directory structure and requires no external database or vendor account.

![Mariner Home with a film ready to resume and more titles from the library](.github/assets/home.jpg)

## What's inside

- **Libraries.** Movies, television and music, with incremental scanning, metadata matching, artwork, collections and smart playlists.
- **Playback.** Direct play, remuxing, adaptive streaming, hardware acceleration, HDR tone mapping and subtitle burn-in.
- **Watch together.** Server-authoritative playback, shared controls, chat and reactions.
- **Households.** Individual accounts, profiles, parental controls, guest links and multilingual interfaces.
- **Administration.** Scheduled jobs, backups, media health, device management, metrics and a documented REST API.

<a name="run-mariner"></a>

## Getting started

| Installation | What you need |
|---|---|
| [Docker quick start](https://github.com/mariner-hq/mariner-docs/blob/main/docs/guide/quick-start.md) | Includes the server, web application, FFmpeg and ffprobe. |
| [Standalone binary](https://github.com/mariner-hq/mariner-docs/blob/main/docs/guide/binary.md) | Bring your own FFmpeg installation. |
| [Build from source](#build-from-source) | Run the latest development version. |

Once Mariner is running, open [localhost:7797](http://localhost:7797). The setup wizard will guide you through creating your administrator account and adding your first library.

## Under the hood

Mariner is built around a Rust workspace, an Axum HTTP API, SQLite and a React web application. FFmpeg handles media processing, with hardware acceleration where available.

The web application and [native Apple clients](https://github.com/mariner-hq/mariner-apple-clients) use the same versioned API.

[Architecture](docs/architecture.md) · [API specification](openapi/spec.json) · [Testing](docs/testing.md) · [Packaging](docs/packaging.md)

## Build from source

You'll need stable Rust, Node.js 26 or newer, pnpm 11.7.0, FFmpeg and ffprobe.

```sh
git clone https://github.com/mariner-hq/mariner.git
cd mariner
pnpm --dir web install --frozen-lockfile
pnpm --dir web run build
cargo run --locked --bin mariner
```

## Contributing

Mariner is under active development. Bug reports, playback compatibility reports, translations and contributions are welcome.

[Contributing](CONTRIBUTING.md) · [Code of conduct](CODE_OF_CONDUCT.md) · [Security](SECURITY.md) · [Changelog](CHANGELOG.md)

Available under your choice of the [MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE) license. [Credits](NOTICE)

<a name="behind-the-lighthouse"></a>

---

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="web/src/components/mariner-logo/logo.svg">
    <img src="web/src/components/mariner-logo/logo-light.svg" width="40" alt="">
  </picture>
</p>
<p align="center"><strong>Built by one Mariner, for the rest of us.</strong></p>
<p align="center"><a href="https://github.com/mariner-hq#behind-the-lighthouse">Behind the Lighthouse</a> · <a href="https://github.com/mariner-hq/.github/blob/main/CONTRIBUTING.md">Contribute</a> · <a href="https://github.com/sponsors/mariner-hq">Support Mariner</a> · <a href="https://github.com/mariner-hq/.github/blob/main/SECURITY.md">Security</a></p>
