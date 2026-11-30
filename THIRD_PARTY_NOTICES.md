# Third-party notices

Tandem's own code is released under the [GNU AGPLv3](LICENSE). The files below come from other projects and keep their own licenses.

| Files | Source | License |
| --- | --- | --- |
| `site/assets/moments/` | [taste-skill](https://github.com/Leonxlnx/taste-skill) | MIT, full text below |
| `poc/ext-idle-notify-v1.xml` | [wayland-protocols](https://gitlab.freedesktop.org/wayland/wayland-protocols) 1.41, Copyright 2015 Martin Gräßlin and 2022 Simon Ser | MIT, full text in the file |
| Figtree, in `site/assets/` | [Figtree](https://github.com/erikdkennedy/figtree) | [SIL OFL 1.1](site/assets/Figtree-OFL.txt) |
| JetBrains Mono, in `site/assets/` | [JetBrains Mono](https://github.com/JetBrains/JetBrainsMono) | [SIL OFL 1.1](site/assets/JetBrains-Mono-OFL.txt) |
| Figtree, in `apps/dashboard/static/fonts/` | [Figtree](https://github.com/erikdkennedy/figtree) | [SIL OFL 1.1](apps/dashboard/static/fonts/Figtree-OFL.txt) |
| Dialog and skeleton behaviour in `apps/dashboard/src/lib/ui/` | Adapted from [BoardUI](https://github.com/BoardUI/boardui) by way of the team's `@fsquare/ui` library | MIT, full text below |

The dashboard also builds with these packages, each under its own license: Svelte and SvelteKit (MIT), [Bits UI](https://github.com/huntabyte/bits-ui) (MIT, Hunter Johnston), [Lucide](https://lucide.dev) (ISC), [TanStack Query](https://tanstack.com/query) (MIT), [openapi-fetch](https://github.com/openapi-ts/openapi-typescript) (MIT) and [Tailwind CSS](https://tailwindcss.com) (MIT).

The Rust recorder builds [SQLite](https://sqlite.org) (public domain) into its binary through [rusqlite](https://github.com/rusqlite/rusqlite) (MIT). On Linux it reads idle time through [wayland-rs](https://github.com/Smithay/wayland-rs) (MIT) and [x11rb](https://github.com/psychon/x11rb) (MIT or Apache-2.0).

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
