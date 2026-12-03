"""Compiled into the native bridge; not imported from a caller-selected module.

Trusted, optional local embedding. Guest has no access to this Python namespace.
"""
import wasmtime as w
from importlib.metadata import version

DISABLED = (
    'wasm_threads', 'shared_memory', 'wasm_tail_call', 'wasm_simd',
    'wasm_relaxed_simd', 'wasm_multi_value', 'wasm_multi_memory', 'wasm_memory64',
    'wasm_component_model', 'wasm_exceptions', 'wasm_function_references',
    'wasm_gc', 'gc_support', 'wasm_wide_arithmetic', 'wasm_custom_page_sizes',
    'wasm_stack_switching',
)


def check_runtime():
    if version('wasmtime') != '51.0.0':
        raise ValueError('unvalidated Wasmtime version: require 51.0.0')


def run(module_bytes, broker, fuel):
    check_runtime()
    if len(module_bytes) > 16384:
        raise ValueError('module exceeds approved 16 KiB limit')
    config = w.Config()
    for flag in DISABLED:
        setattr(config, flag, False)
    config.consume_fuel = True
    config.cranelift_nan_canonicalization = True
    config.max_wasm_stack = 65536
    # Reference types retain pinned defaults: disabling them can yield a NULL
    # engine in this binding. No tables, host refs or linear memory are granted.
    with w.Engine(config) as engine, w.Store(engine) as store:
        store.set_fuel(fuel)
        store.set_limits(memory_size=0, table_elements=0, instances=1, tables=0, memories=0)
        with w.Module(engine, module_bytes) as module, w.Linker(engine) as linker:
            for imp in module.imports:
                if (imp.module != 'input' or imp.name != 'read'
                        or not isinstance(imp.type, w.FuncType)
                        or list(imp.type.params) != [w.ValType.i32()]
                        or list(imp.type.results) != [w.ValType.i64()]):
                    raise ValueError('unsupported import/signature in approved profile')
            if (len(module.exports) != 1 or module.exports[0].name != 'run'
                    or not isinstance(module.exports[0].type, w.FuncType)
                    or list(module.exports[0].type.params)
                    or list(module.exports[0].type.results) != [w.ValType.i64()]):
                raise ValueError('unsupported export/signature in approved profile')
            linker.define_func('input', 'read', w.FuncType([w.ValType.i32()], [w.ValType.i64()]), broker.read)
            instance = linker.instantiate(store, module)
            broker.enter_run()
            return instance.exports(store)['run'](store)
