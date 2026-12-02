"""Käsurea liides: import, kontroll ja veebivaate käivitamine."""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

from . import db, profiles
from .classify import classify_statement
from .parse import ParseError, parse_statement
from .report import render, summarise, to_dict


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="kuluraamat",
        description="Panga kuu väljavõtte import ja kuu kokkuvõte.",
    )
    sub = parser.add_subparsers(dest="command", required=True)

    imp = sub.add_parser(
        "import",
        help="loeb väljavõtte CSV-d ja trükib kuu tulud, kulud ja kontrolli",
    )
    imp.add_argument("files", nargs="+", type=Path, help="CSV fail(id)")
    imp.add_argument("--json", action="store_true", help="masinloetav väljund")
    imp.add_argument(
        "--save", action="store_true", help="salvesta tulemus andmebaasi"
    )
    imp.add_argument("--db", type=Path, default=None, help="andmebaasi fail")

    serve = sub.add_parser("serve", help="käivita veebivaade")
    serve.add_argument("--host", default="127.0.0.1")
    serve.add_argument("--port", type=int, default=8765)
    serve.add_argument(
        "--data-dir", type=Path, default=None, help="profiilide ja andmebaaside kaust"
    )

    return parser


def _exit_code(statement, summary) -> int:
    if not statement.reconciled:
        return 1
    if summary.unreviewed or statement.skipped_rows:
        return 2
    return 0


def _import_files(args: argparse.Namespace) -> int:
    exit_code = 0
    conn = None

    if args.save:
        if args.db:
            target = args.db
        else:
            # Ilma --db kirjutame vaikeprofiili andmebaasi, mitte eraldi faili,
            # mida veebivaade ei näeks.
            data_dir = db.DEFAULT_DATA_DIR.expanduser()
            target = profiles.db_path(data_dir, profiles.default_slug(data_dir))
        conn = db.connect(target)

    try:
        for index, path in enumerate(args.files):
            if index:
                print()
            try:
                statement = parse_statement(path)
            except ParseError as exc:
                print(f"VIGA: {exc}", file=sys.stderr)
                return 1
            except FileNotFoundError:
                print(f"VIGA: faili ei ole: {path}", file=sys.stderr)
                return 1

            warnings = classify_statement(statement)
            statement.warnings.extend(w for w in warnings if w not in statement.warnings)
            summary = summarise(statement)

            if args.json:
                print(json.dumps(to_dict(statement, summary), ensure_ascii=False, indent=2))
            else:
                print(render(statement, summary))

            if conn is not None:
                result = db.store_statement(conn, statement, path.name)
                print(f"\nSalvestatud: {result.message}")

            exit_code = max(exit_code, _exit_code(statement, summary))
    finally:
        if conn is not None:
            conn.close()

    return exit_code


def _serve(args: argparse.Namespace) -> int:
    import uvicorn

    from .api import create_app

    data_dir = (
        Path(args.data_dir).expanduser()
        if args.data_dir
        else db.DEFAULT_DATA_DIR.expanduser()
    )
    print(f"Kuluraamat  → http://{args.host}:{args.port}")
    print(f"Andmed      → {data_dir}")
    print("Peatamiseks Ctrl+C")

    uvicorn.run(
        create_app(args.data_dir),
        host=args.host,
        port=args.port,
        log_level="warning",
    )
    return 0


def main(argv: list[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    if args.command == "serve":
        return _serve(args)
    return _import_files(args)
