# Landing page plan

17 December 2026. The hero stays. Everything below it is replaced, because every section was the same shape (a heading
and a few lines on the left, a pale panel on the right), the "counting" visual was mostly empty space, the tool list sat
in a FAQ answer, and nothing showed the API, which is now the easiest in the category to adopt.

## Rules for every section

- The real thing on screen, never a drawing of a dashboard. No captions under images.
- One idea per section, one or two screens tall. Alternate grounds: white, ice, ink, so the page has a rhythm.
- No claim the product does not back. Beta caveats stay. Official hours are strict rules, and the page says so.
- Fixture data only, as on the existing dashboard image. No real member names or pictures.
- Hover lifts a card 2px, buttons step on hover and press. No pause controls on any animation. Respect reduced motion.

## Sections

| # | Id | Ground | Job | Visual | Status |
|---|---|---|---|---|---|
| 1 | hero | blue | Say what it is, give the install command | 3D mark, coin, dot matrix (kept) | Kept as is |
| 2 | tools | white | Show it works with the agent they already use | Tile wall of 18 agents and editors, plus an honest line on what is not connected | Built |
| 3 | week | ice | Show the product | Real dashboard capture (existing) | Kept |
| 4 | counting | white | One rule, in three situations | Three timelines with lanes You, Agent, Counted, and a verdict on each | Built, replaces the pinned scroll section |
| 5 | privacy | ink | Why it is safe to install | Flow from your computer to Tandem to apps you allow, with what crosses each step | Built |
| 6 | api | ice | Make adoption by programs obvious | Real config and code, one line to change | Built |
| 7 | install | white | Convert | Command, three steps, real `tandem doctor` output (kept) | Kept, new ground |
| 8 | questions | ice | Remove doubts | Plain list, now including what is not supported | Reworked |
| 9 | close | blue | Convert | Wordmark and sign-up (kept) | Kept |

## Assets

| Asset | Where it comes from | Status |
|---|---|---|
| Dashboard capture, desktop and phone | `site/assets/dashboard*.webp`, from the dashboard in demo data | Exists. Needs a refresh when the dashboard changes, and a second capture showing the leaderboard with member pictures (fixture accounts) |
| Tool wall | Names from `docs/harness-matrix.md`; tiles are monograms, so no brand mark is used without a licence check | Built. Real product icons are a follow-up: collect each vendor's published brand asset and its usage terms first, then replace monograms |
| Timelines for the counting section | Built in HTML and CSS from the same lane colours as the dashboard | Built |
| Data flow diagram | Inline SVG-free HTML and CSS | Built |
| Config and code | `sdk/typescript/README.md` quickstart, `docs/harness-matrix.md`, the compat routes | Built, matches the shipped API |
| Social card | `site/share.jpg` | Exists, regenerate once the hero changes |
| Short screen recording of install to first tracked session | Record on a clean machine against the hosted app, no private data | Not done. Needed for beta.6 outreach, not for the page |
| Real tester quotes and counts | Only with consent, after beta.6 | Not done. Nothing invented |

## Not on the page

- A comparison table against other trackers. It waits for the public benchmark, so that every row is measured.
- Any accuracy figure from the research. Those are synthetic.
- Claims about learned counting. Official hours follow the strict rules.
