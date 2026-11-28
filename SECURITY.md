# Security policy

## Scope and expectations

The RentnerProxy app SDK defines the contract between RentnerProxy apps and their platform and ships validators for it. Security-sensitive components include contract validation (manifests, releases, candidates and catalogs), catalog signature verification, package and archive handling in the Rust crates, and the release and publishing automation.

Report a suspected issue with the affected package and version or commit, reproduction steps, impact, and any suggested mitigation. Remove unrelated personal data and live credentials. Revoke or rotate any exposed credential immediately. Checks in this repository do not constitute an independent security certification or a guarantee that every vulnerability has been found.

## Reporting a vulnerability privately

Do not disclose vulnerabilities, exploit details, credentials, or affected private data in public issues or pull requests.

Use the [private security advisory form](https://github.com/RentnerProxy/app-sdk/security/advisories/new). GitHub private vulnerability reporting lets maintainers and invited collaborators discuss the report without public disclosure.

If the form is unavailable, keep the report private. Ask [@RentnerKev](https://github.com/RentnerKev) for a private contact method without posting vulnerability details, or use an existing private conversation with the maintainer. The project does not publish a dedicated private security email address. Do not open a public vulnerability issue as a fallback.

The maintainer coordinates validation, remediation, and disclosure. A fix ships as a patch release of the affected packages. No response-time or fix-time guarantee is currently published. Do not test against someone else's deployment without permission.
