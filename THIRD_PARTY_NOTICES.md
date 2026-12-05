# Third-party notices

Tandem's own code is released under the [GNU AGPLv3](LICENSE). The files below come from other projects and keep their own licenses.

| Files | Source | License |
| --- | --- | --- |
| `site/assets/moments/` | [taste-skill](https://github.com/Leonxlnx/taste-skill) | MIT, full text below |
| `poc/ext-idle-notify-v1.xml` | [wayland-protocols](https://gitlab.freedesktop.org/wayland/wayland-protocols) 1.41, Copyright 2015 Martin Gräßlin and 2022 Simon Ser | MIT, full text in the file |
| Figtree, in `site/assets/` | [Figtree](https://github.com/erikdkennedy/figtree) | [SIL OFL 1.1](site/assets/Figtree-OFL.txt) |
| JetBrains Mono, in `site/assets/` | [JetBrains Mono](https://github.com/JetBrains/JetBrainsMono) | [SIL OFL 1.1](site/assets/JetBrains-Mono-OFL.txt) |
| Allo, bundled into the dashboard from the `allo-font` package | [Allo](https://github.com/joshpuckett/allo) | [SIL OFL 1.1](apps/dashboard/static/licenses/Allo-OFL.txt) |
| `apps/dashboard/src/lib/ui/icons/` | [Kubai Icons](https://github.com/kubai087/kubai-icons) line set ([icons.kubai.design](https://icons.kubai.design/)), path data from `icons-line/` | MIT, full text below |
| Dialog and skeleton behaviour in `apps/dashboard/src/lib/ui/` | Adapted from [BoardUI](https://github.com/BoardUI/boardui) by way of the team's `@fsquare/ui` library | MIT, full text below |

The dashboard also builds with these packages, each under its own license: Svelte and SvelteKit (MIT), [Bits UI](https://github.com/huntabyte/bits-ui) (MIT, Hunter Johnston), [TanStack Query](https://tanstack.com/query) (MIT), [openapi-fetch](https://github.com/openapi-ts/openapi-typescript) (MIT) and [Tailwind CSS](https://tailwindcss.com) (MIT).

The Rust recorder builds [SQLite](https://sqlite.org) (public domain) into its binary through [rusqlite](https://github.com/rusqlite/rusqlite) (MIT). On Linux it reads idle time through [wayland-rs](https://github.com/Smithay/wayland-rs) (MIT) and [x11rb](https://github.com/psychon/x11rb) (MIT or Apache-2.0).

The recorder keeps the device key in the system credential store through [keyring](https://github.com/open-source-cooperative/keyring-rs) 4 and [keyring-core](https://github.com/open-source-cooperative/keyring-core) (MIT or Apache-2.0). On Linux that store is the Secret Service, reached through [zbus-secret-service-keyring-store](https://github.com/open-source-cooperative/zbus-secret-service-keyring-store) (MIT or Apache-2.0), [secret-service](https://github.com/hwchen/secret-service-rs) (MIT or Apache-2.0) and [zbus](https://github.com/z-galaxy/zbus) (MIT), with [async-io](https://github.com/smol-rs/async-io) (MIT or Apache-2.0) and RustCrypto's [aes](https://github.com/RustCrypto/block-ciphers), [cbc](https://github.com/RustCrypto/block-modes) and [hkdf](https://github.com/RustCrypto/KDFs) (MIT or Apache-2.0) for the encrypted session. All of it is Rust, so the Linux binary needs no D-Bus library.

The server checks Hack Club sign-in tokens with [jsonwebtoken](https://github.com/Keats/jsonwebtoken) 9 (MIT, Vincent Prouillet), which verifies RSA signatures through [ring](https://github.com/briansmith/ring). Ring's own license is in its repository.

## Kubai Icons (MIT)

The path data in `apps/dashboard/src/lib/ui/icons/icons.ts` is the outline variant of the Kubai line
icons at stroke width 2, copied from `icons-line/*.json` in the [Kubai Icons
repository](https://github.com/kubai087/kubai-icons). The hover motion in `Icon.svelte` is this
project's own CSS; no file from the Kubai skill is bundled.

```text
MIT License

Copyright (c) 2026 Kubai087 and the Kubai Icons contributors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## BoardUI (MIT)

```text
MIT License

Copyright (c) 2026 Mertcan Dundar Esmergul (BoardUI)

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## taste-skill (MIT)

```text
MIT License

Copyright (c) 2026 Leonxlnx

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## jsonwebtoken (MIT)

```text
The MIT License (MIT)

Copyright (c) 2015 Vincent Prouillet

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```
