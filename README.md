<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="web/src/components/mariner-logo/logo.svg">
    <img src="web/src/components/mariner-logo/logo-light.svg" width="96" alt="Port Light, the Mariner lighthouse">
  </picture>
</p>
<h1 align="center">Mariner Server</h1>

Run your own movie, TV and music library. Mariner reads your folders in place, finds artwork and remembers where you stopped. The Rust server includes the web app. No subscription or vendor account required.

[Docker quick start](https://github.com/mariner-hq/mariner-docs/blob/main/docs/guide/quick-start.md) · [Linux binary](https://github.com/mariner-hq/mariner-docs/blob/main/docs/guide/binary.md) · [Server v0.4.0](https://github.com/mariner-hq/mariner/releases/tag/v0.4.0) · [iPhone app](https://github.com/mariner-hq/mariner-apple-clients)

![Mariner Home with a film ready to resume and more titles from the library](.github/assets/home.jpg)

## Run Mariner

Once the server is running, open [localhost:7797](http://localhost:7797), create the first administrator account and add a media folder. Pick a film, then [start a watch room](https://github.com/mariner-hq/mariner-docs/blob/main/docs/features/watch-together.md) or [send a guest link](https://github.com/mariner-hq/mariner-docs/blob/main/docs/features/guest-sharing.md).

[Documentation](https://github.com/mariner-hq/mariner-docs) · [Playback](https://github.com/mariner-hq/mariner-docs/blob/main/docs/features/playback.md) · [Backups](https://github.com/mariner-hq/mariner-docs/blob/main/docs/guide/backups.md) · [Troubleshooting](https://github.com/mariner-hq/mariner-docs/blob/main/docs/guide/troubleshooting.md)

## Behind the lighthouse

I started building Mariner because my girlfriend and I wanted to have movie nights together. We’re in a long-distance relationship, and even when we can’t share a couch, we still want to laugh at the same moment.

I named Mariner after the woman who raised me and the sea I grew up beside. I’m from Latakia, a port city on Syria’s Mediterranean coast. When I went looking for a name for a project meant to *lead a fleet*, I found one with my mother’s name tucked inside it.

My girlfriend has helped me every step of the way. When she picked the lighthouse for the logo, she reminded me that my own name, **NourAlhadi**, means *the guiding light* in Arabic.

My mother’s name is in the word. Mine is in the picture.

We call the lighthouse **Port Light**. Look at its beam and you’ll see a play button.

Years from now, I want us to be able to sit down on the same couch, open a film we own, and press that button without asking anyone’s permission. That’s why every feature in Mariner will always be free.

*NourAlhadi*

## Build from source

`main` is the development branch. You’ll need stable Rust, Node.js 26+, pnpm 11.7.0, and both `ffmpeg` and `ffprobe` on your `PATH`.

```sh
git clone https://github.com/mariner-hq/mariner.git
cd mariner
pnpm --dir web install --frozen-lockfile
pnpm --dir web run build
cargo run --locked --bin mariner
```

Mariner serves the built app from `web/dist` at [localhost:7797](http://localhost:7797). For custom settings, copy [mariner.toml.example](mariner.toml.example) to `mariner.toml` before starting. For live UI changes, run `pnpm --dir web run dev` in a second terminal.

[Contributing](CONTRIBUTING.md) · [Engineering docs](docs/README.md) · [OpenAPI](openapi/spec.json) · [Security](SECURITY.md) · [MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE) · [Credits](NOTICE)
