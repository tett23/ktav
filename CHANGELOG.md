# Changelog

This file starts after v1.0.0-rc9. Earlier changes are in [GitHub Releases](https://github.com/tett23/ktav/releases).

## Unreleased

### Added

- You can record a project permission for a font whose license terms ktav cannot judge, and for embedding Apache-2.0 and MIT fonts in PDF. `ktav license check --project` lists the terms with a digest. Read them, then pass the digest to `ktav license permission add --reviewed-terms`. [Decision](docs/adr/0090-require-specific-license-documents-and-permit-reviewed-terms.md)
- ktav recognizes the short OFL 1.1 notice used by many Google Fonts and the short Apache 2.0 notice in a font's name table. [Decision](docs/adr/0090-require-specific-license-documents-and-permit-reviewed-terms.md)
- `ktav license check --project` lists other documents in the font's folder in `nearby_documents`. [Decision](docs/adr/0090-require-specific-license-documents-and-permit-reviewed-terms.md)
- The release archives have `THIRD_PARTY_LICENSES/`, the license documents of the third-party code in the binary. [Decision](docs/adr/0092-ship-third-party-licenses-with-the-cli.md)
- `ktav license bom` writes a CycloneDX 1.6 list of the fonts in one output, with what ktav checked for each font. It leaves out the details of your permissions and the folders on your machine. [Decision](docs/adr/0093-write-a-font-bill-of-materials.md)

### Changed

- A license document whose name does not say which font it is for (`LICENSE`, `LICENCE`, `OFL`, `COPYING`, or `UFL`) no longer clears unrelated fonts in the same folder. The following fonts stop. [Decision](docs/adr/0090-require-specific-license-documents-and-permit-reviewed-terms.md)

  | Font | Reason code | Fix |
  | --- | --- | --- |
  | It has its own license text or an unknown license URL, and the folder has only a document with such a name | `license_document_not_specific` | If the document is for the font, rename it to `LICENSE-<font name>.txt`. If not, read the font's terms and record a permission. |
  | It has no license information, and the folder also has fonts of another family | `license_document_not_specific` | Same as above |
  | It has no license information, or only a license URL, and has a recorded permission, and the folder has a license document that does not apply to it or that ktav cannot show | `permission_terms_changed` | Read the terms and record the permission again. |

- `Library::add_project_permission` takes the digest of the reviewed terms as its last argument.
