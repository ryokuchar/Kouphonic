"""GPL-3.0-only. Exclusions shared by project source and adapter exports."""

from pathlib import Path


PUBLIC_CORRESPONDENCE = {
    "adapter-source-input.json", "build-config.json", "ffmpeg-source-used.json",
    "final-import-audit.json", "license-reporting-change.json", "native-license-selection.json",
    "opus-source-used.json", "sdk-files.json",
}
LOCAL_FILES = {
    ".envrc", ".gitconfig", ".git-credentials", ".netrc", "_netrc", ".npmrc", ".pypirc",
    "credentials.json", "credentials.toml", "id_dsa", "id_ecdsa", "id_ed25519", "id_rsa",
    "library.db", "library.db-wal", "library.db-shm", "library.db-journal",
    "playlist-deletion.json", "queue-operation.json", "desktop.ini", "thumbs.db", ".ds_store",
}
LOCAL_SUFFIXES = {
    ".key", ".pem", ".ppk", ".p12", ".pfx", ".dll", ".exe", ".lib", ".obj", ".pdb", ".user",
    ".sqlite", ".sqlite3", ".sqlite-wal", ".sqlite-shm", ".sqlite3-wal",
    ".sqlite3-shm", ".log", ".dmp", ".pyc", ".zip", ".7z",
}
LOCAL_DIRECTORIES = {
    ".aws", ".git", ".gnupg", ".idea", ".ssh", ".vs", ".vscode", "__pycache__", "local-private",
}


def is_local_project_input(relative: Path) -> bool:
    """Apply project exclusions without dropping legitimate upstream source."""
    parts = tuple(part.lower() for part in relative.parts)
    name = relative.name.lower()
    in_data = relative.parent.name.lower() == "data"
    if parts[:2] == ("native", "recipient-correspondence") and len(parts) > 2:
        return len(parts) != 3 or name not in PUBLIC_CORRESPONDENCE
    return (
        any(part in LOCAL_DIRECTORIES for part in parts)
        or parts == ("docs", "current_status.md")
        or name in LOCAL_FILES
        or name == ".env"
        or (name.startswith(".env.") and name != ".env.example")
        or relative.suffix.lower() in LOCAL_SUFFIXES
        or (in_data and name == "settings.json")
        or (in_data and name.startswith(".settings-") and name.endswith(".tmp"))
        or any(parent == "data" and child in {"cache", "logs", "tmp"}
               for parent, child in zip(parts, parts[1:]))
    )
