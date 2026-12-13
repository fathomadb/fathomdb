---
title: Installed artifact provenance independent review
status: APPROVED
target_release: 0.8.37
date: 2026-12-13
---

# Seq-426 installed artifact provenance supplement review

Verdict: APPROVE supplement for the already-authorized sole campaign.
No remaining P1/P2 finding; no rebuild, SDK substitution or model run performed.

Inspected the runner/test changes, actual resolved run plan and protocol
supplement. The absent temporary wheel is no longer demanded as a fresh file
binding. Historical owned receipt stays unchanged; native/wrapper identity is
still fixed to the qualified installed0.8.36 CPU artifact. New bindings point
to actual pip RECORD/direct_url files and are rehashed before use and post-run.

Independently checked using the checkout-owned interpreter, without opening an
SDK store/model:

- Every resolved plan binding hash matches actual bytes, including nativeb335...,
  qualified owned receipt87908769..., runner/statistics/lock/classification and
  installed metadata. All six actual loader assets rehash to their fixed pins.
- _installed_files validates21hashed .py/.pyi/.so installed package entries
  against RECORD and verifies bound metadata paths are the actual distribution
  metadata. Exact wrapper digest77a3e9ca...dee9 matches prior qualified control.
- direct_url's recorded original archiveSHAb7908356...0951 equals the unchanged
  owned-build receipt. Original archive existence isfalse. Provenance explicitly
  says wheel_archive_freshly_rehashed=false and does not assert otherwise.
- New pure origin mismatch test was RED before helper implementation, then
  supplied complete focused GREEN log shows42passed. Independent targeted run:
  exit0,1passed/41deselected. No native inference or campaign attempt was used.

These checks attest installed bytes and recorded origin consistency, not a new
cryptographic proof or fresh rehash of an unavailable archive. Protocol states
that limitation. The same qualified production native is reused; no new build,
model download, identity or stored-vector compatibility change is introduced.

Previous runner approval and all budget/failure guards remain: clean reviewed
commit before run, frozen prospective input/classification hashes, one20minute
CPU campaign/no retries, mandatory target check on every call, ranking quality
unverified, null memory cap without scratch bounds. The historical broad suite
still has17HEAD-reproduced baseline failures; do not relabel it green or repair
unrelated tests to obscure that fact. Final result must preserve actual partial
failures and does not grant a second attempt, treatment or publication.
