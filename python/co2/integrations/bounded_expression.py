"""Independent closed-language provider, with no Wasmtime or Python eval/exec."""
from co2 import _native
from co2.runtime import ProviderInstallation

PROFILE = 'bounded-expression/1'

def expression_installation() -> ProviderInstallation:
    """Return the reviewed native expression-provider installation, if compiled in."""
    factory = getattr(_native, 'expression_installation_v1', None)
    if factory is None:
        raise RuntimeError('Build the native SDK with the expression-provider Cargo feature')
    return factory()  # type: ignore[no-any-return]
