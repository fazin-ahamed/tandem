# Assumptions

- The supplied Ply brief and Signal design system govern new Phase 0 files. Legacy Tangle behavior and interfaces remain unchanged.
- No D1 consented ground-truth dataset or Hack Club reviewer labels are present unless a reproducible manifest proves otherwise.
- Existing Tangle replay scenarios are synthetic regression fixtures. They cannot estimate honest recovery or validate the one-third claim.
- Phase 0 tooling may use the Python standard library because it is research and labeling code, not the shipped daemon. The production daemon decision remains Rust by default and needs a separate ADR before Phase 1.
- All timestamps are numeric seconds. Replay functions sort or reject unordered input explicitly and never read the wall clock.
- The archived Hackatime two-minute rule and current Kairos behavior are different claims. Each gets its own pinned implementation and source notes.
- WakaTime and Hackatime heartbeat inputs are claims, never proof of human work.
- Sample sessions are visibly synthetic. Their numbers are test expectations, not product metrics.
- Local labels contain engaged state, optional S1 through S5 class, annotator identity and timing metadata only. Raw recordings never enter the repository or upload path.
- Uncertain labels remain unseen. They are not converted to zero or full credit.
- Later phases remain blocked until Phase 0 exits with real labeled data and reproducible intervals.
