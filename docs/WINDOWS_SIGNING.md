# Windows code signing

The release workflow signs the Windows app, its uninstaller and both
installers with [Azure Artifact Signing](https://learn.microsoft.com/azure/artifact-signing/overview)
([#558](https://github.com/firn-labs/unkai-mail/issues/558)). Without the setup
below, releases are built unsigned, as before.

## How it works

- `.github/actions/windows-signing` gets Microsoft's signing client, in a fixed
  version with a checked hash, and writes its settings.
- `src-tauri/tauri.signing.conf.json` makes Tauri call
  `src-tauri/installer/sign.ps1` for every file. Tauri creates its own updater
  signatures (`.sig`) after that, so they match the signed installers.
- There is no certificate file and no password. GitHub confirms to Azure which
  repository and environment the job belongs to (OpenID Connect), and Azure
  only signs for the environment `windows-signing`.
- If signing fails, the Windows build fails. Nothing is uploaded unsigned by
  accident once signing is set up.

## Setup

You need a paid Azure subscription (free and trial ones are refused), a
registered organization with a website, and an email address on its domain. See
[Microsoft's quickstart](https://learn.microsoft.com/azure/artifact-signing/quickstart)
for each step in detail and the [price list](https://azure.microsoft.com/pricing/details/artifact-signing/).

### 1. Azure account

1. In the [Azure portal](https://portal.azure.com), open your subscription →
   **Resource providers** and register `Microsoft.CodeSigning`.
2. Create an **Artifact Signing account**: region *West Europe*, plan *Basic*.
3. In the account → **Access control (IAM)**, give yourself the role
   *Artifact Signing Identity Verifier*.

### 2. Identity validation

1. In the account → **Identity validations** → *Organization* → **New identity**
   → *Public*.
2. Enter the organization exactly as in the public register. Its legal name is
   what Windows shows as the publisher and can't be changed later.
3. Confirm the email within seven days, then prove your own identity with an ID
   document and the Microsoft Authenticator app.

Microsoft takes 1 to 30 business days and may ask for documents.

### 3. Certificate profile

In the account → **Certificate profiles**, create one of the type
*Public Trust* with the validated identity.

### 4. Access for GitHub

1. In [Microsoft Entra](https://entra.microsoft.com) → **App registrations**,
   create an app, such as `unkai-mail-signing`. Don't create a client secret.
2. In the app → **Certificates & secrets** → **Federated credentials**, add one
   for *GitHub Actions deploying Azure resources*: organization `firn-labs`,
   repository `unkai-mail`, entity type *Environment*, name `windows-signing`.
3. In the certificate profile → **Access control (IAM)**, give this app the role
   *Artifact Signing Certificate Profile Signer*.

### 5. GitHub environment

1. In the repository → **Settings** → **Environments**, create
   `windows-signing`.
2. Under **Deployment branches and tags**, choose *Selected branches and tags*
   and add the tag rule `v*` and the branch `main`. Without this, every branch
   could sign.
3. Add these **variables** (none of them is secret):

| Variable | Value |
|---|---|
| `AZURE_CLIENT_ID` | Application (client) ID of the app |
| `AZURE_TENANT_ID` | Directory (tenant) ID of the app |
| `AZURE_SIGNING_ENDPOINT` | `https://weu.codesigning.azure.net` for West Europe |
| `AZURE_SIGNING_ACCOUNT` | Name of the Artifact Signing account |
| `AZURE_SIGNING_PROFILE` | Name of the certificate profile |

### 6. Test

Run **Actions** → *Windows signing test* on `main`. It signs a small program and
prints the publisher. When it is green, the next release is signed.

Then correct the notes that say the Windows installers are unsigned: in
`README.md`, `docs/INSTALL.md` and `RELEASE_NOTES_TEMPLATE.md`.

## Good to know

- SmartScreen can still warn at first. The reputation now belongs to the
  publisher and carries over from release to release, instead of starting at
  zero with each one.
- The identity validation expires. Microsoft sends reminders from 60 days before;
  if it isn't renewed, signing stops. Installers that are already signed stay
  valid.
- To stop signing, delete the variable `AZURE_SIGNING_ACCOUNT`.
