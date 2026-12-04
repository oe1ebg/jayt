"""The native file dialog needs exactly one Linux backend (rfd panics at build time with none)."""
import pathlib
import tomllib

ROOT = pathlib.Path(__file__).resolve().parents[2]
BACKENDS = {'gtk3', 'xdg-portal'}


def dialog_entry():
    text = (ROOT / 'Cargo.toml').read_text(encoding='utf-8')
    return tomllib.loads(text)['workspace']['dependencies']['tauri-plugin-dialog']


def check_backend(entry):
    """Return a problem description, or None when the declaration is fine."""
    if not isinstance(entry, dict) or entry.get('default-features', True):
        return None
    chosen = BACKENDS & set(entry.get('features', []))
    if len(chosen) != 1:
        return f'expected exactly one of {sorted(BACKENDS)}, found {sorted(chosen)}'
    return None


def test_workspace_dialog_plugin_has_one_linux_backend():
    entry = dialog_entry()
    assert check_backend(entry) is None
    assert entry['version'] == '2.8.3'
    assert entry['features'] == ['gtk3']


def test_no_backend_is_rejected():
    assert check_backend({'version': '2.8.3', 'default-features': False}) is not None


def test_both_backends_are_rejected():
    entry = {'version': '2.8.3', 'default-features': False, 'features': ['gtk3', 'xdg-portal']}
    assert check_backend(entry) is not None
