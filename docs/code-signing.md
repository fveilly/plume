# Code signing policy

This page says who makes the Windows installers of Plume Narrative Studio, how, and what a signature on them means.

**The releases are not signed for Windows yet.** The project intends to ask the SignPath Foundation for a certificate. Once it has one, this will apply to every signed release:

> Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by [SignPath Foundation](https://signpath.org).

Windows will then show SignPath Foundation as the publisher.

## What is signed

- Only the Plume app and its installer, built from this repository by its [release workflow](../.github/workflows/release.yml) on a computer of GitHub. Nothing built on a personal computer is signed or published.
- Each release belongs to one public tag, and its build can be read in the [actions](https://github.com/fveilly/plume/actions) of the repository.
- The product name and the version in the files are those of the release.

## Who decides

| Role | Who |
|---|---|
| Authors, who change the code | [fveilly](https://github.com/fveilly) |
| Reviewers, who read every change proposed by someone else | [fveilly](https://github.com/fveilly) |
| Approvers, who accept each signature by hand | [fveilly](https://github.com/fveilly) |

Everyone with a role must use multi-factor authentication on GitHub and on SignPath.

## Privacy

This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it.

[Privacy](privacy.md) lists each case, among them the AI provider that an author chooses and the search for new versions, which is off until the author agrees to it. The terms of these services are their own: [OpenAI](https://openai.com/policies/row-privacy-policy/), [GitHub](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement).

## Changes to the computer, and how to undo them

The installer puts Plume in the folder of the current user, adds shortcuts, and installs Microsoft's WebView2 if Windows does not have it. To remove Plume, see [Uninstall Plume](user-guide.md#uninstall-plume).

## Report a problem

If a signed file looks wrong, or does something it should not, [report it privately](https://github.com/fveilly/plume/security/advisories/new). See also [Security](../SECURITY.md).
