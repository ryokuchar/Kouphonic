"""Resolve and verify the four runtime images named by the active source graph."""
import hashlib

from private_output import private_output


RUNTIME_DLLS = {"kouphonic_ffmpeg_adapter.dll", "avcodec-62.dll", "avformat-62.dll", "avutil-60.dll"}
RETAINED_GRAPH = "02068A92596250C28F859CE4C2729940008308B0AA03801CA9E52D7ACF753066"


def runtime_nodes(graph):
    nodes = graph["nodes"]
    if len(nodes) != len(RUNTIME_DLLS) or {node["name"] for node in nodes} != RUNTIME_DLLS:
        raise ValueError("Unexpected native runtime file set")
    return nodes


def runtime_sources(root, graph, graph_sha256):
    nodes = runtime_nodes(graph)
    if graph_sha256 == RETAINED_GRAPH:
        directory = root / "local-private/preserved/native/build-inputs/matched-runtime"
    else:
        directory = private_output(root / "local-private/native-builds/runtime" / graph_sha256,
                                   area="native-builds")
    sources = []
    for node in nodes:
        path = directory / node["name"]
        if path.is_symlink() or path.is_junction() or not path.is_file():
            raise ValueError(f"Missing plain runtime image for the active graph: {path}")
        digest = hashlib.sha256(path.read_bytes()).hexdigest().upper()
        if path.stat().st_size != node["bytes"] or digest != node["sha256"].upper():
            raise ValueError(f"Runtime image differs from the active graph: {path}")
        sources.append((path, node))
    return sources
