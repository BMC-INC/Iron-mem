# How IronMem is maintained

IronMem uses a maintainer-led model. [James D. Benton Jr.](https://github.com/kingjames831)
is the repository owner and [code owner](.github/CODEOWNERS). He decides project
scope, reviews proposed changes, resolves disagreements and approves releases.
GitHub permissions determine who can perform each operation. A passing check
alone does not grant release authority.

[Tyler](https://github.com/tstrause-execlayer) is the designated backup
maintainer. On December 9, 2026 the owner confirmed that Tyler has agreed to
the role and has the knowledge to independently triage issues, review and
merge changes, and maintain and release IronMem within a week of a handoff.
If the owner becomes unavailable, Tyler is responsible for those duties.
This designation describes responsibility and competence. Effective GitHub
permissions must be verified separately.

## Decisions and responsibilities

* Contributors open an [issue](https://github.com/BMC-INC/Iron-mem/issues)
  to explain the problem and tradeoffs. They follow [the guide](CONTRIBUTING.md),
  include regression tests and update affected user instructions. Anyone can
  review a public proposal or document a disagreement on its issue or PR.
* The maintainer triages reports, reviews changes against privacy and
  compatibility requirements, evaluates test results and records the decision
  in the issue or pull request. A new proposal with additional evidence can
  reopen a decision. Suspected vulnerabilities go through the
  [private process](SECURITY.md).
* For a release, the maintainer verifies the intended revision and version,
  checks platform and assurance results, reviews dependency findings and
  release notes, and verifies the published archives against the manifest.
  A checksum alone does not authenticate its publisher.

## Continuity check

A backup needs independent repository access, product knowledge and release
authority. Verify all three before relying on a handoff. Use separate accounts.
Do not share credentials. Rehearse issue triage, review of a small change,
a clean build and a draft release. Record the date, tested rights, results
and any missing permissions. If the maintainer is unavailable, the designated
successor must be able to perform issue, merge and release duties within a week.
This checklist describes how to test readiness. It does not certify a handoff.
