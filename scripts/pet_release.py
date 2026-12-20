"""Prepare, verify, and publish the pet fork's GitHub-hosted releases."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import urllib.error
import urllib.request

REQUIRED_TESTS = [
    "app::owned_transcript::tests::owned_transcript_uses_full_width_above_the_pet",
    "app::owned_transcript::tests::fullscreen_question_mouse_copy_routes_without_answering",
    "app::owned_transcript::tests::composer_thumbnails_follow_draft_deletion_and_resize",
    "app::tests::resize_reflow_preserves_transcript_width_when_pet_is_enabled",
    "chatwidget::tests::status_and_layout::added_history_with_pet_uses_full_terminal_width",
    "chatwidget::tests::status_and_layout::ambient_pet_preserves_history_wrap_width",
    "chatwidget::tests::status_and_layout::ambient_pet_preserves_stream_width_and_reserves_composer_text_width",
    "chatwidget::tests::status_and_layout::ambient_pet_reclaims_footer_width_only_outside_sprite_rows",
    "chatwidget::tests::status_and_layout::ambient_pet_fits_beside_short_and_multiline_composers",
    "chatwidget::tests::status_and_layout::ambient_pet_fits_beside_expanded_questions",
    "chatwidget::tests::status_and_layout::ambient_pet_hides_when_the_composer_viewport_cannot_fit_it",
    "chatwidget::tests::status_and_layout::ambient_pet_hides_notification_text_overlay",
    "bottom_pane::chat_composer::footer_state::tests::ambient_pet_footer_width_keeps_status_input_and_cursor_aligned",
    "bottom_pane::chat_composer::status_surface::tests::"
    "shortcut_help_stays_above_the_prompt_and_bottom_status",
    "bottom_pane::chat_composer::status_surface::tests::"
    "shortcut_help_keeps_bottom_anchored_composer_status_and_cursor_stable",
    "bottom_pane::chat_composer::status_surface::tests::"
    "shortcut_help_keeps_input_and_close_hint_visible_when_height_is_tiny",
    "bottom_pane::chat_composer::status_surface::tests::"
    "shortcut_help_close_row_uses_runtime_binding_and_narrow_fallback",
    "bottom_pane::shortcut_overlay::tests::shortcut_overlay_uses_runtime_bindings_and_wsl_paste",
    "bottom_pane::shortcut_overlay::tests::shortcut_overlay_leaves_remapped_tab_and_function_keys_available",
    "bottom_pane::shortcut_overlay::tests::shortcut_overlay_keyboard_follows_held_modifiers",
    "bottom_pane::shortcut_overlay::tests::shortcut_keyboard_fallback_keeps_modifier_navigation_visible",
    "bottom_pane::shortcut_overlay::tests::shortcut_keyboard_adapts_to_probed_and_unknown_terminal_colors",
    "bottom_pane::shortcut_overlay::tests::shortcut_keyboard_keeps_diagram_for_keys_outside_us_layout",
    "bottom_pane::shortcut_overlay::tests::shortcut_overlay_clipping_preserves_customization_in_small_areas",
    "pets::ambient::tests::ambient_sprite_only_clears_its_own_rows",
    "pets::tests::clearing_before_frame_clips_old_sprite_after_terminal_resize",
    "pets::tests::kitty_pet_image_clear_deletes_without_moving_cursor",
    "pets::tests::kitty_local_file_pet_image_uses_file_reference_without_inline_payload",
    "tui::tests::synchronized_frame_keeps_clear_text_and_sprite_in_one_update",
    "tui::tests::synchronized_frame_finishes_after_draw_error",
]
TEST_FILTER = " | ".join([
    *(f"test(={name})" for name in REQUIRED_TESTS),
    "test(bottom_pane::async_questions::)",
    "test(bottom_pane::question_tests::)",
    # These isolated terminal tests are compiled only on Unix.
    "test(=tui::owned_screen_tests::owned_screen_resize_preserves_text_under_the_previous_sixel_pet)",
    "test(=tui::owned_screen_tests::owned_screen_editor_return_after_resize_preserves_text_under_the_previous_sixel_pet)",
    "test(=tui::owned_screen_tests::synchronized_owned_screen_resize_preserves_text_under_the_previous_sixel_pet)",
])


BRANCH = "pet-composer-layout"
ROOT = Path(__file__).resolve().parent.parent
ASSETS = [
    {"name": "codex-pet-win32-x64.tgz", "target": "x86_64-pc-windows-msvc",
     "os": "win32", "arch": "x64",
     "binary": "vendor/x86_64-pc-windows-msvc/bin/codex.exe"},
    {"name": "codex-pet-linux-x64.tgz", "target": "x86_64-unknown-linux-musl",
     "os": "linux", "arch": "x64",
     "binary": "vendor/x86_64-unknown-linux-musl/bin/codex"},
]


def run(*args, cwd=ROOT, capture=False):
    print("+", " ".join(map(str, args)), flush=True)
    result = subprocess.run(list(map(str, args)), cwd=cwd, check=True,
                            text=True, stdout=subprocess.PIPE if capture else None)
    return result.stdout.strip() if capture else None


def api(path, repository=None):
    repository = repository or os.environ["GITHUB_REPOSITORY"]
    request = urllib.request.Request(
        f"https://api.github.com/repos/{repository}/{path}",
        headers={"Authorization": f"Bearer {os.environ['GH_TOKEN']}",
                 "Accept": "application/vnd.github+json"},
    )
    try:
        with urllib.request.urlopen(request, timeout=60) as response:
            return json.load(response)
    except urllib.error.HTTPError as error:
        if error.code == 404:
            return None
        raise


def write_json(path, value):
    path.write_text(json.dumps(value, indent=2) + "\n", encoding="utf-8")


def latest_native_release():
    release = api("releases/latest", repository="openai/codex")
    tag = release["tag_name"] if release is not None else ""
    match = re.fullmatch(r"rust-v([0-9]+\.[0-9]+\.[0-9]+)", tag)
    if match is None or release.get("draft") or release.get("prerelease"):
        raise RuntimeError(f"Expected an official stable Codex release tag, got {tag!r}")
    return tag, match.group(1)


def prepare(directory, verify_only=False):
    directory.mkdir(parents=True, exist_ok=True)
    if verify_only:
        base = run("git", "rev-parse", "HEAD", capture=True)
    else:
        run("git", "fetch", "origin", BRANCH)
        base = run("git", "rev-parse", "FETCH_HEAD", capture=True)
    latest = None if verify_only else api("releases/latest")
    # Promotion pushes must not chase upstream changes that arrived during the previous build.
    if (os.environ.get("GITHUB_EVENT_NAME") == "push" and latest is not None
            and latest["tag_name"].endswith("-" + base)):
        with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
            output.write("build=false\n")
        return
    upstream_release, native_version = latest_native_release()
    if verify_only:
        upstream = None
        candidate = base
    else:
        run("git", "checkout", "--detach", base)
        run("git", "fetch", "https://github.com/openai/codex.git", "main")
        upstream = run("git", "rev-parse", "FETCH_HEAD", capture=True)
        run("git", "config", "user.name", "github-actions[bot]")
        run("git", "config", "user.email", "41898282+github-actions[bot]@users.noreply.github.com")
        run("git", "merge", "--no-edit", upstream)
        candidate = run("git", "rev-parse", "HEAD", capture=True)
    # A new official native version needs a build even when the source candidate is unchanged.
    unchanged = (latest is not None and latest["tag_name"].endswith("-" + candidate)
                 and latest["tag_name"].startswith(f"pet-v{native_version}-pet."))
    skip_build = unchanged and os.environ.get("GITHUB_EVENT_NAME") != "schedule"
    version = f"{native_version}-pet.{os.environ['GITHUB_RUN_NUMBER']}.{os.environ['GITHUB_RUN_ATTEMPT']}"
    metadata = {"base": base, "commit": candidate, "upstream": upstream,
                "upstream_release": upstream_release, "native_version": native_version,
                "version": version, "repository": os.environ["GITHUB_REPOSITORY"],
                "tag": f"pet-v{version}-{candidate}", "assets": ASSETS}
    if verify_only:
        metadata["verify_only"] = True
    write_json(directory / "candidate.json", metadata)
    if candidate != base:
        run("git", "branch", "-f", "pet-candidate", candidate)
        run("git", "bundle", "create", directory / "candidate.bundle",
            "refs/heads/pet-candidate", "^" + base)
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
        output.write(f"base={base}\ncommit={candidate}\nversion={version}\n")
        output.write(f"build={'false' if skip_build else 'true'}\n")


def restore(directory):
    metadata = json.loads((directory / "candidate.json").read_text())
    if metadata["commit"] != metadata["base"]:
        run("git", "fetch", directory / "candidate.bundle", "refs/heads/pet-candidate")
    run("git", "checkout", "--detach", metadata["commit"])
    actual = run("git", "rev-parse", "HEAD", capture=True)
    if actual != metadata["commit"]:
        raise RuntimeError("The checked-out source does not match the prepared candidate")


def stamp(directory):
    """Apply the prepared release identity to build inputs without changing the source commit."""
    metadata = json.loads((directory / "candidate.json").read_text())
    cargo_toml = ROOT / "codex-rs" / "Cargo.toml"
    source = cargo_toml.read_text(encoding="utf-8")
    pattern = r'(?m)(^\[workspace\.package\]\s*\nversion\s*=\s*)"[^"]+"'
    stamped, count = re.subn(pattern, rf'\g<1>"{metadata["native_version"]}"', source)
    if count != 1:
        raise RuntimeError("Could not stamp [workspace.package].version in Cargo.toml")
    cargo_toml.write_text(stamped, encoding="utf-8")
    # Cargo's workspace update refreshes local versions while retaining locked external dependencies.
    run("cargo", "update", "--workspace", cwd=ROOT / "codex-rs")


def verify_tests(target):
    # Fail when upstream removes/renames a required test, rather than passing zero tests.
    args = ["-p", "codex-tui", "--locked", "--target", target,
            "--build-jobs=4", "--cargo-profile", "dev-small", "-E", TEST_FILTER]
    listing = json.loads(run("cargo", "nextest", "list", *args,
                             "--message-format", "json", cwd=ROOT / "codex-rs", capture=True))
    selected = {name for suite in listing["rust-suites"].values()
                for name, case in suite["testcases"].items()
                if not case["ignored"] and case["filter-match"]["status"] == "matches"}
    missing = set(REQUIRED_TESTS) - selected
    if missing:
        raise RuntimeError(f"Missing required pet regression tests: {sorted(missing)}")
    run("just", "test", *args, "--test-threads=4", "--no-tests=fail")


def publish(directory, assets_dir):
    metadata = json.loads((directory / "candidate.json").read_text())
    if metadata.get("verify_only"):
        raise RuntimeError("Verification candidates cannot be published")
    for asset in metadata["assets"]:
        path = assets_dir / asset["name"]
        if not path.is_file() or path.stat().st_size == 0:
            raise RuntimeError(f"Missing release asset: {path}")
    release = {key: metadata[key] for key in (
        "version", "native_version", "upstream_release", "commit", "upstream", "repository", "assets"
    )}
    write_json(assets_dir / "release.json", release)
    paths = [assets_dir / asset["name"] for asset in metadata["assets"]]
    paths.append(assets_dir / "release.json")
    installer = assets_dir / "pet_install.py"
    shutil.copyfile(ROOT / "scripts" / "pet_install.py", installer)
    paths.append(installer)
    checksums = []
    for path in paths:
        with path.open("rb") as stream:
            checksums.append(f"{hashlib.file_digest(stream, 'sha256').hexdigest()}  {path.name}")
    sums = assets_dir / "SHA256SUMS"
    sums.write_text("\n".join(checksums) + "\n", encoding="utf-8")
    run("git", "fetch", "origin", BRANCH)
    actual = run("git", "rev-parse", "FETCH_HEAD", capture=True)
    if actual != metadata["base"]:
        raise RuntimeError("Fork changed during verification; rerun against its new tip")
    run("git", "push", "origin", f"{metadata['commit']}:refs/heads/{BRANCH}")
    notes = assets_dir / "notes.md"
    notes.write_text(
        f"Pet layout fork, source `{metadata['commit']}`, upstream `{metadata['upstream']}`.\n\n"
        f"Native Codex version `{metadata['native_version']}` matches official release "
        f"`{metadata['upstream_release']}`.\n\n"
        f"[Matching source archive](https://github.com/{metadata['repository']}/archive/{metadata['commit']}.tar.gz) "
        "includes vendored bubblewrap source, dependency lockfiles and build scripts. "
        "Use the native version recorded in release.json with the stamp and build steps in "
        "`.github/workflows/pet-release.yml` to rebuild these packages.\n\n"
        "Windows x64 and Linux x64 packages passed the pet regression tests and clean npm installation smoke checks.\n\n"
        "Install or update (choose your platform):\n\n"
        "```sh\n"
        f"npm install -g https://github.com/{metadata['repository']}/releases/download/{metadata['tag']}/codex-pet-win32-x64.tgz\n"
        f"npm install -g https://github.com/{metadata['repository']}/releases/download/{metadata['tag']}/codex-pet-linux-x64.tgz\n"
        "codex-pet\n```\n\n"
        "These are fork builds, not OpenAI-signed releases. No compiler or npm registry account is required.\n",
        encoding="utf-8",
    )
    # A draft is invisible to /latest until every asset has been uploaded.
    run("gh", "release", "create", metadata["tag"], *paths, sums,
        "--target", metadata["commit"], "--draft", "--title", f"Codex Pet {metadata['version']}",
        "--notes-file", notes)
    run("gh", "release", "edit", metadata["tag"], "--draft=false", "--latest")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=["prepare", "restore", "stamp", "test", "publish"])
    parser.add_argument("--directory", type=Path, default=ROOT / "candidate")
    parser.add_argument("--assets-dir", type=Path, default=ROOT / "release-assets")
    parser.add_argument("--target")
    parser.add_argument("--verify-only", action="store_true")
    args = parser.parse_args()
    if args.command == "prepare":
        prepare(args.directory.resolve(), verify_only=args.verify_only)
    elif args.command == "restore":
        restore(args.directory.resolve())
    elif args.command == "stamp":
        stamp(args.directory.resolve())
    elif args.command == "test":
        verify_tests(args.target)
    else:
        publish(args.directory.resolve(), args.assets_dir.resolve())


if __name__ == "__main__":
    main()
