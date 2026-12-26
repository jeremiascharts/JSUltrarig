"""Compare two offline V099 trials. Never opens an audio device or writes PCM."""
import argparse
import hashlib
import json
import pathlib
import re
import subprocess

ROOT = pathlib.Path(__file__).resolve().parent.parent


def metrics(log):
    end = [line for line in log.splitlines() if " ms · PC " in line][-1]
    fields = {
        "halves": r"DMA (\d+)",
        "resets": r"reinicios (\d+)",
        "irq11": r"\(11, (\d+)\)",
    }
    result = {key: int(re.search(pattern, end)[1]) for key, pattern in fields.items()}
    m = re.search(r"DMA inválido (\d+) · PCM (\d+) valores, (\d+) distintos de cero", log)
    result.update(zip(("invalid", "values", "nonzero"), map(int, m.groups())))
    return result


def check(control, probe):
    for trial in (control, probe):
        if (trial["invalid"] or trial["resets"] > 1 or trial["halves"] < 16
                or trial["irq11"] < 15 or trial["values"] != trial["halves"] * 128):
            raise ValueError(f"DMA o reinicios fuera de referencia: {trial}")
    if control["nonzero"] or not probe["nonzero"]:
        raise ValueError("No se pudo distinguir el vector del silencio")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("v099", type=pathlib.Path)
    parser.add_argument("output", type=pathlib.Path, help="New directory")
    parser.add_argument("--us", type=int, default=10, choices=range(1, 1001), metavar="1..1000")
    args = parser.parse_args()
    exe = ROOT / "target/release/js-ultrarig-virtual"
    args.output.mkdir()
    result = {"host_sha256": hashlib.sha256(exe.read_bytes()).hexdigest(),
              "saradc_us": args.us, "ultrarig_verified": False, "physical_audio": False}
    for key, option in (("silence", "--tank-5s"), ("vector", "--tank-vector")):
        run = subprocess.run([str(exe), option, str(args.v099), str(args.us)],
                             stdout=subprocess.PIPE, stderr=subprocess.STDOUT, encoding="utf-8")
        (args.output / (key + ".txt")).write_text(run.stdout, encoding="utf-8")
        run.check_returncode()
        result[key] = metrics(run.stdout)
    check(result["silence"], result["vector"])
    result["v099_response"] = True
    result["v099_sha256"] = hashlib.sha256(args.v099.read_bytes()).hexdigest()
    text = json.dumps(result, indent=2)
    (args.output / "comparison.json").write_text(text + "\n", encoding="utf-8")
    print(text)


if __name__ == "__main__":
    main()
