"""Every script that runs vite in a package using @jayt/ui builds the ui data files first."""
import json
import pathlib
import re

ROOT = pathlib.Path(__file__).resolve().parents[2]
UI = '@jayt/ui'
UI_BUILD = re.compile(r'pnpm\s+(?:-F|--filter)\s+' + re.escape(UI) + r'\s+(?:run\s+)?build\b')
# The bundler: `vite` (dev server) or `vite build`; `vite preview` only serves an existing build.
VITE = re.compile(r'(?<![\w@/-])vite(?:\s+build\b|\s*$|\s*&&)')
PNPM_RUN = re.compile(r'pnpm\s+(?:run\s+)?([\w:-]+)')


def manifests():
    out = []
    for pattern in ('apps/*/package.json', 'packages/*/package.json'):
        for path in sorted(ROOT.glob(pattern)):
            data = json.loads(path.read_text(encoding='utf-8'))
            if UI in data.get('dependencies', {}) and data.get('name') != UI:
                out.append((path, data))
    return out


def builds_ui_before_vite(scripts, name, seen=()):
    """True when every vite call in script `name` is preceded by the ui build."""
    if name in seen:
        return False
    parts = re.split(r'&&', scripts[name])
    built = False
    for part in parts:
        part = part.strip()
        if UI_BUILD.search(part):
            built = True
            continue
        if VITE.search(part) and not built:
            return False
        ref = PNPM_RUN.match(part)
        if ref and ref.group(1) in scripts and ref.group(1) != 'tauri':
            if builds_ui_before_vite(scripts, ref.group(1), seen + (name,)) and \
                    UI_BUILD.search(scripts[ref.group(1)]):
                built = True
    return True


def test_there_are_apps_depending_on_the_ui_package():
    assert manifests()


def test_vite_scripts_build_the_ui_first():
    problems = []
    for path, data in manifests():
        scripts = data.get('scripts', {})
        for name, command in scripts.items():
            if VITE.search(command) and not builds_ui_before_vite(scripts, name):
                problems.append(f'{path.relative_to(ROOT)}:{name} lacks ui build: {command}')
    assert not problems, '\n'.join(problems)
