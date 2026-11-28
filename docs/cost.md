# Conditional server cost model

## Status

This is an arithmetic scenario, not a measured deployment or capacity guarantee. Prices are planning assumptions in USD and need current provider quotes before launch.

## Workload at the upload cap

| Input | Value |
| --- | ---: |
| Active users | 10,000 |
| Maximum upload per user per day | 5 MB |
| Aggregate upload per day | 50 GB |
| Aggregate upload per 30-day month | 1.50 TB |
| Hot-storage estimate with 20 percent overhead | 1.80 TB |
| Average ingress before bursts and protocol overhead | 0.579 MB/s |

The service rejects uploads above the per-account daily cap. Typical traffic should be much lower, but this model prices the cap rather than an invented average.

## Monthly scenario

| Item | Assumption | Cost |
| --- | --- | ---: |
| Application and Postgres VM | 8 vCPU, 32 GB RAM, 2 TB NVMe | $160 |
| Object storage | 1.50 TB retained at $0.02 per GB-month | $30 |
| Egress | 1 TB at $0.08 per GB | $80 |
| Backups | 2 TB at $0.005 per GB-month | $10 |
| Monitoring | Fixed allowance | $25 |
| Independent witness | Fixed allowance | $20 |
| Burst and price reserve | Fixed allowance | $100 |
| Total | Conditional on the assumptions above | **$425** |

The $75 headroom to the $500 cap is not proof that the VM can sustain the workload. JSON verification, signature verification, Postgres write amplification, checkpoint publication and audit openings need a load test at this exact shape. The 2 TB disk also leaves limited operational headroom after filesystem and database overhead, so retention or disk size may need adjustment.

## Transparency storage

Batch payloads stay in Postgres for the declared retention window. Transparency tiles and daily checkpoints go to object storage. Signed checkpoints are additionally published to a public git repository with an independent witness. Raw local evidence segments are not part of this hosting model and leave the device only during consented audit openings.

## Release measurements required

1. Sustained and burst ingestion at 50 GB/day equivalent, with p50, p95 and p99 latency and error rates.
2. Postgres disk growth, WAL retention, backup duration and restore duration at 1.8 TB estimated hot storage.
3. Daily checkpoint and witness cost, object-storage requests and verifier download size.
4. Cost and latency for random audit openings, including the worst allowed segment count.
5. Current provider prices, egress rules, alerts and an explicit shutdown threshold if the $500 monthly cap is approached.
