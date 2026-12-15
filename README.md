<p align="center">
  <img src=".github/assets/port-light.jpg" width="100%" alt="Mariner — Your media. Your server. Your rules, forever.">
</p>

<p align="center">
  <strong>A self-hosted media server for the movies and shows you own.</strong><br>
  Built in Rust. No vendor account, no subscription, no features behind a paywall.
</p>

<p align="center">
  <a href="#run-mariner"><strong>Get started</strong></a> &nbsp;·&nbsp;
  <a href="https://github.com/mariner-hq/mariner-docs">Documentation</a> &nbsp;·&nbsp;
  <a href="https://github.com/mariner-hq/mariner-docs/blob/main/docs/roadmap.md">Roadmap</a> &nbsp;·&nbsp;
  <a href="#behind-the-lighthouse">Our story</a> &nbsp;·&nbsp;
  <a href="CONTRIBUTING.md">Contribute</a>
</p>

<p align="center">
  <img src=".github/assets/home.jpg" width="100%" alt="Mariner Home with a sample library: resume Blue Hour, start a watch room, or pick up one of four other films.">
</p>

## From a folder to movie night

Point Mariner at the folders you already have. It reads the files where they are, matches titles to artwork and metadata, and puts your library in a browser. You keep the originals and decide who gets to watch.

**Pick up where you left off.** Resume last night’s film, jump to the next episode, or browse all your movie folders together. If you’re caught up, Home picks a title from your library each day.

**Watch together, even from different cities.** Open a [watch room][together] and invite someone in. When either of you pauses, rewinds a scene, or hits play again, the whole room follows.

**Share one film, not the keys to your server.** Send a friend an [expiring guest link][sharing]. They can watch that title without creating an account or browsing the rest of your collection.

## Run Mariner

| What you want | Where to start |
| :--- | :--- |
| A container with the server, web app, and FFmpeg included | [Docker quick start][quick-start] |
| A native install using your own FFmpeg | [Binary installation][binary] |
| The latest development code | [Build from source](#build-from-source) |

Open **[localhost:7797](http://localhost:7797)** on the machine running Mariner, or use the server’s address from another device. The first account you create becomes the administrator. Choose your media folders in the setup wizard, let the scan finish, then open a title and press **Play**.

[First run][first-run] · [Library setup][libraries] · [Remote access][remote] · [Troubleshooting][help]

## What happens when you press Play?

Mariner checks what your browser can handle before asking your server to do extra work.

| Playback mode | When Mariner uses it |
| :--- | :--- |
| **Direct play** | The browser can play the original file. Mariner sends just the bytes the player requests. |
| **Remux** | The browser supports the audio and video but needs a different container. Mariner repackages the tracks without re-encoding them. |
| **Transcode** | The tracks need conversion. FFmpeg produces an adaptive HLS stream, using hardware acceleration when available. |

Once Mariner has analyzed a video, its detail page shows the likely playback mode. See the [playback guide][playback] for how it decides, or the [benchmarks](docs/benchmarks.md) for what we measured.

<details>
<summary><strong>Explore the rest of Mariner</strong></summary>

- **At the controls:** [Subtitles][subtitles], [intro and credits detection][markers], [seek previews][trickplay], and [downloads][downloads].
- **Around the house:** [Accounts and profiles][users], [parental controls][parental], and [color themes][themes].
- **On the server:** [Administration][admin], [configuration][config], [backups][backups], and the [API reference][api].

</details>

## Behind the lighthouse

I started building Mariner because my girlfriend and I wanted to have movie nights together. We’re in a long-distance relationship, and even when we can’t share a couch, we still want to laugh at the same moment.

I named Mariner after the woman who raised me and the sea I grew up beside. I’m from Latakia, a port city on Syria’s Mediterranean coast. When I went looking for a name for a project meant to *lead a fleet*, I found one with my mother’s name tucked inside it.

My girlfriend has helped me every step of the way. When she picked the lighthouse for the logo, she reminded me that my own name, **NourAlhadi**, means *the guiding light* in Arabic.

My mother’s name is in the word. Mine is in the picture.

We call the lighthouse **Port Light**. Look at its beam and you’ll see a play button.

Years from now, I want us to be able to sit down on the same couch, open a film we own, and press that button without asking anyone’s permission. That’s why every feature in Mariner will always be free.

— NourAlhadi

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

### Join the project

Found a file that won’t play? [Tell us what happened][bug]. Want to change how Mariner works? Start with the [contributing guide](CONTRIBUTING.md) and [code of conduct](CODE_OF_CONDUCT.md). Please [report security issues privately](SECURITY.md).

[Architecture](docs/architecture.md) · [Testing](docs/testing.md) · [Engineering docs](docs/README.md) · [OpenAPI](openapi/spec.json)

Mariner is available under your choice of the [MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE) license. See [NOTICE](NOTICE) and **About & Credits** in the app for the people and services behind the metadata, artwork, and subtitles.

---

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="web/src/components/mariner-logo/logo.svg">
    <img src="web/src/components/mariner-logo/logo-light.svg" width="48" alt="Port Light">
  </picture>
  <br>
  <em>Built by one mariner, for the rest of us.</em>
</p>

[quick-start]: https://github.com/mariner-hq/mariner-docs/blob/main/docs/guide/quick-start.md
[binary]: https://github.com/mariner-hq/mariner-docs/blob/main/docs/guide/binary.md
[first-run]: https://github.com/mariner-hq/mariner-docs/blob/main/docs/guide/first-run.md
[libraries]: https://github.com/mariner-hq/mariner-docs/blob/main/docs/guide/libraries.md
[remote]: https://github.com/mariner-hq/mariner-docs/blob/main/docs/guide/remote-access.md
[help]: https://github.com/mariner-hq/mariner-docs/blob/main/docs/guide/troubleshooting.md
[backups]: https://github.com/mariner-hq/mariner-docs/blob/main/docs/guide/backups.md
[together]: https://github.com/mariner-hq/mariner-docs/blob/main/docs/features/watch-together.md
[sharing]: https://github.com/mariner-hq/mariner-docs/blob/main/docs/features/guest-sharing.md
[playback]: https://github.com/mariner-hq/mariner-docs/blob/main/docs/features/playback.md
[subtitles]: https://github.com/mariner-hq/mariner-docs/blob/main/docs/features/subtitles.md
[markers]: https://github.com/mariner-hq/mariner-docs/blob/main/docs/features/markers.md
[trickplay]: https://github.com/mariner-hq/mariner-docs/blob/main/docs/features/trickplay.md
[downloads]: https://github.com/mariner-hq/mariner-docs/blob/main/docs/features/downloads.md
[users]: https://github.com/mariner-hq/mariner-docs/blob/main/docs/features/users.md
[parental]: https://github.com/mariner-hq/mariner-docs/blob/main/docs/features/parental-controls.md
[themes]: https://github.com/mariner-hq/mariner-docs/blob/main/docs/features/themes.md
[admin]: https://github.com/mariner-hq/mariner-docs/blob/main/docs/features/admin.md
[config]: https://github.com/mariner-hq/mariner-docs/blob/main/docs/reference/configuration.md
[api]: https://github.com/mariner-hq/mariner-docs/blob/main/docs/reference/api.md
[bug]: https://github.com/mariner-hq/mariner/issues/new?template=bug_report.md
