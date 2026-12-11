# Development entry points

Use [development](../../docs/DEVELOPMENT.md) to select the ordinary build, a named test, fixture mapping, or exact-runtime staging.
New build, check, fixture-map and native-candidate output belongs in the corresponding area below ignored `local-private/`.
The Python and PowerShell private-output helpers reject preserved storage, Windows path aliases and reparse ancestors before these build/control entry points write output.
They require a quiescent namespace; they do not lock against concurrent path replacement.
The native-profile runner isolates its Cargo target and intermediates below `local-private/build/{target,intermediates}/native-profile/` because the root package declares a different binary with the same `application_native_smoke` name.

## Retained policy-bound workflows

`application-working.ps1`, `stage-application-working.py`, the four `application-opus-*.py` scripts and `build-application-opus-avheap.py` retain exact policy1012-bound bytes.
They write generated state to historical namespaces such as `dev/target/application-working/`, which now exposes preserved inputs through an ignored compatibility junction.
Do not select these retained workflows for new output in the migrated layout.
Changing a bound script requires a reviewed policy successor or a separately scoped successor tool; copying new hashes into admission records does not establish that review.
Their presence preserves source identity and is not a current execution recipe.
