"""The package against the API contract `spec/dictionary/binding_api.json` (ADR 0015): every function is there with the
arguments of the contract, its result has the keys of the contract, every error kind is the contract's, and the machine
classes take the contract's options. The JavaScript package is tested against the same file."""
import inspect

import pytest

import jayt
from contract import (
    Samples,
    check_action,
    check_result,
    check_type,
    example_args,
    load,
    optional_args,
    required_args,
)

CONTRACT = load()
FUNCTIONS = CONTRACT["functions"]
SAMPLES = Samples(CONTRACT)
CLASSES = CONTRACT["machines"]["classes"]


def call(name, args):
    return getattr(jayt, name)(**args)


def test_the_contract_names_every_public_function_and_class():
    declared = set(FUNCTIONS) | set(CLASSES)
    # what the package adds to the contract is the error type and its list of kinds, the document alias
    extra = {"JaytError", "ERROR_KINDS", "Document"}
    assert set(jayt.__all__) == declared | extra


@pytest.mark.parametrize("name", sorted(FUNCTIONS))
def test_a_function_has_the_arguments_of_the_contract(name):
    fn = getattr(jayt, name)
    params = list(inspect.signature(fn).parameters.values())
    spec = FUNCTIONS[name]["args"]
    assert [p.name for p in params] == [a["name"] for a in spec]
    for p, a in zip(params, spec):
        if a.get("optional"):
            assert p.default == a["default"], "%s(%s)" % (name, a["name"])
        else:
            assert p.default is inspect.Parameter.empty, "%s(%s) must be required" % (name, a["name"])


@pytest.mark.parametrize("name", sorted(FUNCTIONS))
def test_a_function_returns_the_keys_of_the_contract(name):
    f = FUNCTIONS[name]
    args = example_args(f, SAMPLES)
    check_result(call(name, args), f["result"], args, CONTRACT, name)


@pytest.mark.parametrize(
    "name,option",
    [(n, a["name"]) for n, f in sorted(FUNCTIONS.items()) for a in optional_args(f)],
)
def test_every_optional_argument_is_accepted(name, option):
    f = FUNCTIONS[name]
    args = example_args(f, SAMPLES, with_optional=option)
    check_result(call(name, args), f["result"], args, CONTRACT, "%s(%s)" % (name, option))


def test_the_results_of_the_by_argument_functions_differ_as_declared():
    f = FUNCTIONS["dump"]
    plain = call("dump", example_args(f, SAMPLES))
    decoded = call("dump", example_args(f, SAMPLES, with_optional="decoded"))
    assert "hex" in plain and "hex" not in decoded


def test_a_build_with_a_document_template_and_one_with_a_file_template_agree():
    doc = SAMPLES.get("ft3185_document")
    wire = SAMPLES.get("ft3185_wire")
    assert jayt.build(doc, template=doc)["data"] == jayt.build(doc, template=wire)["data"] == wire


# ---- errors --------------------------------------------------------------------------------------------------------------

KINDS = CONTRACT["error_kinds"]


def test_the_error_kinds_are_the_contracts():
    assert list(jayt.ERROR_KINDS) == [k["name"] for k in KINDS]
    doc = inspect.getdoc(jayt.JaytError)
    for k in KINDS:
        assert "``%s``" % k["name"] in doc, "%s is not documented on JaytError" % k["name"]
    assert set(CONTRACT["error_attributes"]) == {"kind", "message", "offset", "region"}
    e = jayt.JaytError("parse", "m", 4, "r")
    assert (e.kind, e.message, e.offset, e.region) == ("parse", "m", 4, "r")


@pytest.mark.parametrize("kind", [k for k in KINDS if k["reach"] == "function"], ids=lambda k: k["name"])
def test_every_function_error_kind_is_reachable(kind):
    ex = kind["example"]
    args = SAMPLES.resolve(ex["args"])
    with pytest.raises(jayt.JaytError) as e:
        call(ex["function"], args)
    assert e.value.kind == kind["name"]
    if kind["name"] == "parse":
        assert isinstance(e.value.offset, int) and isinstance(e.value.region, str)
    else:
        assert e.value.offset is None and e.value.region is None


def test_the_functions_list_only_declared_error_kinds():
    names = {k["name"] for k in KINDS}
    for n, f in FUNCTIONS.items():
        assert set(f["errors"]) <= names, n


def test_the_kinds_of_the_transports_and_the_driver_are_raised_there():
    import jayt.serial as js

    # driver: a machine that stalls; transport: a port that cannot be opened (the fake `serial` module refuses)
    class Stalled:
        path = "read"

        def start(self):
            return []

    class Port:
        def close(self):
            pass

    with pytest.raises(jayt.JaytError) as e:
        js.run(Stalled(), Port())
    assert e.value.kind == "driver"

    class Refusing:
        PARITY_NONE, PARITY_EVEN, PARITY_ODD = "N", "E", "O"

        @staticmethod
        def Serial(*a, **k):
            raise OSError("no such port")

    import sys
    import types

    fake = types.ModuleType("serial")
    fake.PARITY_NONE, fake.PARITY_EVEN, fake.PARITY_ODD = "N", "E", "O"
    fake.Serial = Refusing.Serial
    fake.tools = types.ModuleType("serial.tools")
    fake.tools.list_ports = types.ModuleType("serial.tools.list_ports")
    saved = {k: sys.modules.get(k) for k in ("serial", "serial.tools", "serial.tools.list_ports")}
    sys.modules.update({"serial": fake, "serial.tools": fake.tools, "serial.tools.list_ports": fake.tools.list_ports})
    try:
        with pytest.raises(jayt.JaytError) as e:
            js.open_port("ftx1", "/dev/none")
    finally:
        for k, v in saved.items():
            if v is None:
                sys.modules.pop(k, None)
            else:
                sys.modules[k] = v
    assert e.value.kind == "transport" and "no such port" in str(e.value)


# ---- machines ------------------------------------------------------------------------------------------------------------


def required_options(spec):
    """The example values of the required options of a class (the write machines' `target`)."""
    return {o["name"]: SAMPLES.resolve(o["example"]) for o in spec["options"] if not o.get("optional")}


@pytest.mark.parametrize("name", sorted(CLASSES))
def test_a_machine_class_takes_the_options_of_the_contract(name):
    cls = getattr(jayt, name)
    spec = CLASSES[name]
    base = required_options(spec)
    m = cls(**base)
    assert m.radio == spec["radio"] and m.path == spec["path"]
    if base:
        with pytest.raises(TypeError):
            cls()  # a required option cannot be left out
    every = {}
    for o in spec["options"]:
        if o.get("optional"):
            value = SAMPLES.resolve(o["example"])
            every[o["name"]] = value
            assert cls(**base, **{o["name"]: value}).radio == spec["radio"], o["name"]
    assert cls(**base, **every).radio == spec["radio"]
    for o in spec["options"]:
        if o.get("optional"):
            assert cls(**base, **{o["name"]: o["default"]}).radio == spec["radio"], "the default of %s" % o["name"]
    with pytest.raises(TypeError):
        cls(**base, no_such_option=1)


def test_the_options_of_a_write_machine_after_the_target_are_keywords_only():
    for name, spec in CLASSES.items():
        if spec["path"] == "write":
            with pytest.raises(TypeError):
                getattr(jayt, name)(SAMPLES.resolve(spec["options"][0]["example"]), True)


def test_the_paths_of_the_classes_are_the_contracts():
    assert {n for n, c in CLASSES.items() if c["path"] == "write"} == {"Ftx1Write", "Ft3185Write"}


@pytest.mark.parametrize("name", sorted(CLASSES))
def test_a_machine_has_the_members_of_the_contract(name):
    members = CONTRACT["machines"]["members"]
    m = getattr(jayt, name)(**required_options(CLASSES[name]))
    for p in members["properties"]:
        check_type(getattr(m, p["name"]), p["type"], CONTRACT, p["name"])
    for method in members["methods"]:
        args = [1.5 if a["type"] == "number" else b"" for a in method["args"]]
        out = getattr(m, method["name"])(*args)
        check_type(out, members["returns"], CONTRACT, method["name"])


def test_an_action_is_one_of_the_records_of_the_contract():
    m = jayt.Ftx1Identify()
    seen = set()
    actions = m.start()
    actions += m.tick(60.0)
    actions += m.disconnected()
    for a in actions:
        check_action(a, CONTRACT, "action")
        seen.add(a["type"])
    assert {"set_baud", "wait", "send", "failed"} <= seen
    # `done` and `progress` come out of the replays of the conformance transcripts (integration tier)
    assert set(CONTRACT["actions"]["records"]) == {
        "send", "wait", "set_baud", "save_backup", "progress", "done", "failed"
    }


def test_the_opt_ins_of_the_read_path_are_the_ones_the_spec_names():
    assert jayt.Ftx1Read(opt_ins=["cat_settings", "p105"]).path == "read"
    with pytest.raises(jayt.JaytError) as e:
        jayt.Ftx1Read(opt_ins=["link_change"])
    assert e.value.kind == "request" and "cat_settings, p105" in str(e.value)


def test_cat_and_p105_are_options_of_the_read_and_default_to_the_opt_ins():
    # asking for a read whose opt-in is not open is allowed: the gate then ends the sequence `refused` (the replay of the
    # conformance transcript `ftx1_read_p105_gated`, integration tier); the machine itself is made
    for kw in ({"p105": True}, {"cat": True}, {"cat": False, "opt_ins": ["cat_settings"]}):
        assert jayt.Ftx1Read(plan="none", **kw).path == "read"
