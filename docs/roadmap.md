# IronMem roadmap through December 2027

Approved December 9, 2026. These priorities guide scope decisions over the next
year. The order reflects dependencies between the work. Dates are planning
windows and do not guarantee a release.

| Window | Priority | How we will judge progress |
| --- | --- | --- |
| December 2026 to March 2027 | Local recall quality | Compare retrieval changes on fixed offline fixtures. Report incorrect or unsupported recall alongside successful matches. Keep the default path usable without a cloud key. |
| April to June 2027 | Evidence and recovery | Test that recalled material leads back to its source and that interrupted restores and damaged snapshots leave usable data intact. Publish reproducible recovery checks. |
| July to September 2027 | SDK and client compatibility | Exercise the Python and TypeScript clients against supported interfaces and track changes to tool schemas and errors. Document upgrades before removing a supported behavior. |
| October to December 2027 | Verifiable releases | Make archive verification repeatable from a clean checkout. Document signing identity, signature verification and recovery from a compromised signing identity. Test verification against altered files. |

## Out of scope

IronMem will not require a hosted memory service or a cloud model for core local
use. Remote storage, gateways and external model providers remain optional.
We will not trade away source traceability or recovery checks to improve a
benchmark score. Report changes in scope through the [project decision process](../GOVERNANCE.md).
