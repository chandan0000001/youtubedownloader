"""Check repository-local Markdown links using the Git documentation inventory."""
from pathlib import Path
import re
import subprocess
from urllib.parse import unquote,urlsplit


def check_file(path, root):
    errors=[]
    content=re.sub(r'```.*?```','',path.read_text(encoding='utf-8'),flags=re.S)
    for match in re.finditer(r'!?\[[^\]]*\]\(([^)]+)\)',content):
        target=match.group(1).split(' "',1)[0].strip('<>')
        url=urlsplit(target)
        if url.scheme or url.netloc or not url.path or target.startswith('/'):
            continue
        resolved=(path.parent/unquote(url.path)).resolve()
        if not resolved.is_relative_to(root.resolve()) or not resolved.exists():
            errors.append(f'{path.relative_to(root)}: missing/escaping local link {target}')
    return errors


def main():
    root=Path(__file__).resolve().parents[2]
    names=subprocess.check_output(['git','ls-files','*.md'],cwd=root,text=True).splitlines()
    # New current guides are also checked before their first commit; showcase work is excluded.
    names=sorted(set(names)|{str(p.relative_to(root)) for p in (root/'docs').glob('*.md')})
    errors=[error for name in names for error in check_file(root/name,root)]
    if errors:
        raise SystemExit('\n'.join(errors))
    print(f'Checked {len(names)} Markdown files from Git/current guides; local links passed. External URLs are not probed.')

if __name__=='__main__':
    main()
