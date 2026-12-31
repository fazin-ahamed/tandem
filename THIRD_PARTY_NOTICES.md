# Third-party notices

Tandem's own code is released under the [GNU AGPLv3](LICENSE). The files below come from other projects and keep their own licenses.

| Files | Source | License |
| --- | --- | --- |
| JetBrains Mono, in `apps/dashboard/src/lib/fonts/` | [JetBrains Mono](https://github.com/JetBrains/JetBrainsMono) | [SIL OFL 1.1](apps/dashboard/static/licenses/JetBrains-Mono-OFL.txt) |
| Anybody (Latin subset), in `apps/recorder/src/fonts/` | [Anybody](https://github.com/Etcetera-Type-Co/Anybody) | [SIL OFL 1.1](apps/recorder/src/fonts/Anybody-OFL.txt) |
| Allo, which `apps/recorder` installs as the `allo-font` package | [Allo](https://github.com/joshpuckett/allo) | [SIL OFL 1.1](https://github.com/joshpuckett/allo) |
| Gabarito (Latin subsets and single weights), in `site/assets/fonts/`, `apps/dashboard/src/lib/fonts/` and `apps/desktop/assets/fonts/` | [Gabarito](https://github.com/naipefoundry/gabarito) | [SIL OFL 1.1](site/assets/fonts/Gabarito-OFL.txt) |
| Agent logos in `site/assets/agents/` and `apps/desktop/assets/agents/` | [gilbarbara/logos](https://github.com/gilbarbara/logos), LobeHub and Oh My Pi, each listed in `credits.json` | CC0 1.0 or MIT, full text below. The marks are their makers' trademarks |
| `site/assets/hackclub.svg` | [Hack Club](https://hackclub.com/brand/) | Hack Club's mark, shown to say Tandem is built for Hack Club |
| `apps/dashboard/src/lib/ui/icons/`, `apps/recorder/src/lib/Kubai.svelte` | [Kubai Icons](https://github.com/kubai087/kubai-icons) line set ([icons.kubai.design](https://icons.kubai.design/)), path data from `icons-line/` | MIT, full text below |
| Dialog and skeleton behaviour in `apps/dashboard/src/lib/ui/` | Adapted from [BoardUI](https://github.com/BoardUI/boardui) by way of the team's `@fsquare/ui` library | MIT, full text below |

The dashboard also builds with these packages, each under its own license: Svelte and SvelteKit (MIT), [Bits UI](https://github.com/huntabyte/bits-ui) (MIT, Hunter Johnston), [TanStack Query](https://tanstack.com/query) (MIT), [openapi-fetch](https://github.com/openapi-ts/openapi-typescript) (MIT) and [Tailwind CSS](https://tailwindcss.com) (MIT).

The desktop app in `apps/desktop/` draws its window with [gpui](https://github.com/zed-industries/zed/tree/main/crates/gpui) (Apache-2.0, Zed Industries). Its tray icon uses [ksni](https://github.com/iovxw/ksni) (Unlicense) on Linux and [tray-icon](https://github.com/tauri-apps/tray-icon) (MIT or Apache-2.0) on macOS and Windows. It also contains, unchanged, [dwrote](https://github.com/servo/dwrote-rs) on Windows and [option-ext](https://github.com/soc/option-ext) ([MPL 2.0](https://www.mozilla.org/MPL/2.0/), source at those links) and [tiny-keccak](https://github.com/debris/tiny-keccak) (CC0 1.0).

The optional managed Codex hook service in `apps/cloud/` uses the [Model Context Protocol TypeScript SDK](https://github.com/modelcontextprotocol/typescript-sdk) and [Zod](https://github.com/colinhacks/zod), both under the MIT license. The generated repository hooks require neither package.

The Rust recorder builds [SQLite](https://sqlite.org) (public domain) into its binary through [rusqlite](https://github.com/rusqlite/rusqlite) (MIT). On Linux it reads idle time through [wayland-rs](https://github.com/Smithay/wayland-rs) (MIT) and [x11rb](https://github.com/psychon/x11rb) (MIT or Apache-2.0).

The recorder uses [keyring-core](https://github.com/open-source-cooperative/keyring-core), [apple-native-keyring-store](https://github.com/open-source-cooperative/apple-native-keyring-store) and [windows-native-keyring-store](https://github.com/open-source-cooperative/windows-native-keyring-store) (MIT or Apache-2.0) to keep device keys in the system credential store. Linux uses [zbus-secret-service-keyring-store](https://github.com/open-source-cooperative/zbus-secret-service-keyring-store) and [secret-service](https://github.com/open-source-cooperative/secret-service-rs) (MIT or Apache-2.0) with RustCrypto's [aes](https://github.com/RustCrypto/block-ciphers), [cbc](https://github.com/RustCrypto/block-modes) and [hkdf](https://github.com/RustCrypto/KDFs) (MIT or Apache-2.0) for encrypted sessions. The Linux recorder and tray use [zbus](https://github.com/z-galaxy/zbus), [zruntime](https://github.com/z-galaxy/zruntime) and [zocket](https://github.com/z-galaxy/zocket) (MIT) for D-Bus.

The server checks Hack Club sign-in tokens with [jsonwebtoken](https://github.com/Keats/jsonwebtoken) 9 (MIT, Vincent Prouillet), which verifies RSA signatures through [ring](https://github.com/briansmith/ring). Ring's own license is in its repository.

## Kubai Icons (MIT)

The path data in `apps/dashboard/src/lib/ui/icons/icons.ts` and `apps/recorder/src/lib/Kubai.svelte` is the outline variant of the Kubai line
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

## LobeHub agent icons

MIT License

Copyright (c) 2023 LobeHub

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
Source: https://github.com/lobehub/lobe-icons/tree/c71762f85b4eb965f369de91a1063cd5cebbd623/packages/static-svg/icons

## Oh My Pi icon

MIT License

Copyright (c) 2025 Mario Zechner
Copyright (c) 2025-2026 Can Bölük
Copyright (c) 2026 Stencil Labs, Inc.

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
