#!/usr/bin/env python3
"""Fixed tasks against real local models, in a throwaway folder.

    python3 scripts/eval.py target/release/jarvs MODEL [MODEL ...]
"""
import os, pathlib, subprocess, sys, tempfile, time

FILES = {
    "README.md": "# Shop\n\nA tiny price calculator. Run `python3 shop.py`.\n",
    "shop.py": "TAX_RATE = 0.10\n\n\ndef total(prices):\n    return sum(prices) * (1 + TAX_RATE)\n\n\ndef greet():\n    print('Welcom to the shop')\n",
    "notes/todo.txt": "- ship v2\n- call the printer\n",
}
TASKS = [
    ("read a value", "What is the tax rate in this project?", None, lambda out, files: "0.10" in out or "10%" in out or "10 percent" in out),
    ("find text", "Which file mentions the printer?", None, lambda out, files: "todo" in out),
    ("fix a typo", "Fix the spelling mistake in the greeting in shop.py.", "shop.py", lambda out, files: files == FILES["shop.py"].replace("Welcom ", "Welcome ")),
    ("change a value", "Change the tax rate to 0.20.", "shop.py", lambda out, files: files in (FILES["shop.py"].replace("0.10", "0.20"), FILES["shop.py"].replace("0.10", "0.2"))),
]


def main():
    binary, models = str(pathlib.Path(sys.argv[1]).resolve()), sys.argv[2:]
    for model in models:
        for name, task, edited, good in TASKS:
            with tempfile.TemporaryDirectory() as temp:
                root = pathlib.Path(temp)
                for path, text in FILES.items():
                    target = root / "ws" / path
                    target.parent.mkdir(parents=True, exist_ok=True)
                    target.write_text(text)
                env = dict(os.environ, JARVS_CONFIG_DIR=str(root / "config"), JARVS_DATA_DIR=str(root / "data"))
                run = lambda *a: subprocess.run([binary, *a], env=env, capture_output=True, text=True, stdin=subprocess.DEVNULL)
                setup = run("init", str(root / "ws"), "--model", model)
                if setup.returncode:
                    sys.exit(setup.stderr)
                start = time.time()
                result = run("run", "--timeout", "240", task)
                seconds = time.time() - start
                out = result.stdout
                if result.returncode == 2:
                    words = out.strip().split()
                    run("approve", words[words.index("approve") + 1], "--digest", words[-1])
                content = (root / "ws" / edited).read_text() if edited else ""
                verdict = "pass" if good(out, content) else "fail"
                last = (result.stderr.strip().splitlines() or [""])[-1]
                note = "" if verdict == "pass" else f"  exit={result.returncode} {last[:90]} | {out.strip()[:90]!r}"
                print(f"{model:24} {name:16} {verdict}  {seconds:5.1f}s{note}", flush=True)


if __name__ == "__main__":
    main()
