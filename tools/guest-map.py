#!/usr/bin/env python3
"""Validate guest-map references and print all published variants at a PC."""
import argparse
import hashlib
import json
from pathlib import Path


def read(path, pc, publications=None):
    with path.open() as stream:
        header = json.loads(next(stream))
        if header.get("schema") != 1 or header.get("kind") != "header":
            raise ValueError(f"Unsupported index in {path}")
        origin = header["origin"]
        ranges = path.with_name("wasm-ranges.json")
        bound = None
        if ranges.exists():
            from final_ranges import bind
            module = path.parent / ("code.wasm" if origin["kind"] == "dynamic" else "zig-out/bin/program.wasm")
            bound = json.loads(ranges.read_text())
            if bind(path, module) != bound:
                raise ValueError(f"Final ranges mismatch in {path}")
        if origin["kind"] == "dynamic":
            digest = hashlib.sha256(path.with_name("code.wasm").read_bytes()).hexdigest()
            if digest != origin["wasm_sha256"]:
                raise ValueError(f"Module mismatch in {path}")
        bodies, sites, regions = set(), {}, []
        for record in map(json.loads, stream):
            if record["kind"] == "ir":
                bodies.add((record["unit"], record["function"]))
            elif record["kind"] == "region":
                regions.append(record)
            elif record["kind"] == "site":
                sites[record["pc"]] = record
        orders = []
        if publications is not None and origin["kind"] == "dynamic":
            for order, publication in publications.pop(digest, []):
                if (set(publication["entries"]) != set(sites)
                        or len(publication["entries"]) != len(sites)
                        or publication["requested"] not in sites):
                    raise ValueError(f"Registration mismatch at publication {order} in {path}")
                orders.append(order)
            if not orders:
                raise ValueError(f"Module absent or repeated in supplied session indexes: {path}")
        for site in sites.values():
            anchor = site["ir"]
            if (anchor["unit"], anchor["function"]) not in bodies:
                raise ValueError(f"Missing body for {site['pc']} in {path}")
            if pc is not None and int(site["pc"], 16) == pc:
                if bound:
                    export = bound["sites"][site["pc"]]
                    site["shared_entry_body"] = dict(export=export, **bound["ranges"][export])
                if orders:
                    site["publications"] = orders
                print(json.dumps({"origin": origin, **site}))
        for region in regions:
            for n, point in enumerate(region["boundaries"]):
                if point["completed"] != n or point["pc"] not in sites:
                    raise ValueError(f"Bad recovery point in {path}")
        if pc is None:
            print(f"{path}  {len(sites)} sites, {len(bodies)} bodies, {len(regions)} regions")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("indexes", type=Path, nargs="+")
    parser.add_argument("--pc", type=lambda x: int(x, 0))
    parser.add_argument("--session", type=Path, help="Verify all dynamic registrations using a Node execution report")
    args = parser.parse_args()
    publications = None
    if args.session:
        session = json.loads(args.session.read_text())
        if session.get("schema") != 1 or len(session["publications"]) != session["loaded"]:
            raise ValueError("Invalid session report")
        publications = {}
        for order, publication in enumerate(session["publications"]):
            publications.setdefault(publication["sha256"], []).append((order, publication))
    for index in args.indexes:
        read(index, args.pc, publications)
    if publications:
        raise ValueError(f"Missing dynamic indexes for {sorted(publications)}")
