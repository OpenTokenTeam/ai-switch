#!/usr/bin/env bash
# 发版：把 target/dist/ 里的 dmg（macOS）和 exe（Windows）同时发到 GitHub Release 和 Gitee 发行版（tag 都是 v<版本>，文件名不变）。
#
#   scripts/release.sh 0.0.6             # 实际发布
#   scripts/release.sh 0.0.6 --dry-run   # 只打印将要执行的步骤，不调用 gh、不请求 Gitee
#
# GitHub：用 gh（先 gh auth login），仓库 OpenTokenTeam/ai-switch。
# Gitee：环境变量 GITEE_TOKEN（私人令牌，需要 projects 权限），仓库 gif001/ai-switch；没设就跳过 Gitee。
# 令牌只经 stdin 交给 curl，不出现在命令行参数和输出里。
# 更新说明：target/dist/RELEASE_NOTES.md（可选），以 "- " 开头的行会显示为更新说明。
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

GITHUB_REPO=OpenTokenTeam/ai-switch
GITEE_OWNER=gif001
GITEE_REPO=ai-switch
GITEE_BRANCH=master
GITEE_API="https://gitee.com/api/v5/repos/$GITEE_OWNER/$GITEE_REPO"

usage() { echo "用法：scripts/release.sh <版本> [--dry-run]" >&2; exit 2; }

VERSION=""
DRY=0
for a in "$@"; do
  case "$a" in
    --dry-run) DRY=1 ;;
    -h|--help) usage ;;
    -*) echo "未知参数：$a" >&2; usage ;;
    *) [[ -z "$VERSION" ]] || usage; VERSION="${a#v}" ;;
  esac
done
[[ -n "$VERSION" ]] || usage
[[ "$VERSION" =~ ^[0-9]+(\.[0-9]+){0,2}$ ]] || { echo "版本号不对：$VERSION（例：0.0.6）" >&2; exit 2; }
TAG="v$VERSION"

# 版本号要和 Cargo.toml 一致，否则装上新版还会提示更新
CARGO_VER="$(sed -n 's/^version = "\(.*\)"/\1/p' crates/ot-switch/Cargo.toml | head -1)"
if [[ "$CARGO_VER" != "$VERSION" ]]; then
  echo "crates/ot-switch/Cargo.toml 的版本是 $CARGO_VER，和 $VERSION 不一致" >&2
  [[ $DRY == 1 ]] || exit 1
fi

DIST=target/dist
shopt -s nullglob
DMGS=("$DIST"/AI-Switch-"$VERSION"-*.dmg "$DIST"/AI-Switch-"$VERSION"-*.exe)
shopt -u nullglob
if [[ ${#DMGS[@]} -eq 0 ]]; then
  echo "target/dist/ 里没有 AI-Switch-$VERSION-*.dmg / .exe，先运行 scripts/package-macos.sh、scripts/package-windows.sh" >&2
  [[ $DRY == 1 ]] || exit 1
  DMGS=("$DIST/AI-Switch-$VERSION-dktoken.dmg" "$DIST/AI-Switch-$VERSION-opentoken.dmg" "$DIST/AI-Switch-$VERSION-xiaozhang.dmg")
  echo "（dry-run：假定安装包是 ${DMGS[0]}）"
fi
for f in "${DMGS[@]}"; do
  if [[ -f "$f" ]]; then
    size=$(stat -f %z "$f" 2>/dev/null || stat -c %s "$f")
    # Gitee 单个附件上限 100 MB
    if (( size > 100 * 1024 * 1024 )); then
      echo "$(basename "$f") 超过 100 MB，Gitee 传不上去" >&2
      exit 1
    fi
  fi
done

NOTES_FILE="$DIST/RELEASE_NOTES.md"
if [[ -f "$NOTES_FILE" ]]; then
  NOTES="$(cat "$NOTES_FILE")"
else
  NOTES="- AI Switch $TAG"
fi
TITLE="AI Switch $TAG"

run() {
  printf '+'
  printf ' %q' "$@"
  printf '\n'
  [[ $DRY == 1 ]] || "$@"
}

echo "== 发布 $TAG：${DMGS[*]##*/}"
[[ $DRY == 1 ]] && echo "（dry-run：不会实际执行）"

# ---------- GitHub ----------
echo
echo "== GitHub Release（$GITHUB_REPO）"
if [[ $DRY == 0 ]] && ! command -v gh >/dev/null; then
  echo "没有 gh 命令，先安装 GitHub CLI 并 gh auth login" >&2
  exit 1
fi
run gh release create "$TAG" "${DMGS[@]}" \
  --repo "$GITHUB_REPO" --title "$TITLE" --notes "$NOTES" --latest

# ---------- Gitee ----------
echo
echo "== Gitee 发行版（$GITEE_OWNER/$GITEE_REPO）"
if [[ -z "${GITEE_TOKEN:-}" ]]; then
  echo "没有设置 GITEE_TOKEN，跳过 Gitee。设置后重新运行，或在 https://gitee.com/$GITEE_OWNER/$GITEE_REPO/releases/new 手动发布"
  echo "（tag $TAG，目标分支 $GITEE_BRANCH，上传同样的 dmg 和 exe，文件名不变）。"
  exit 0
fi

# 令牌写进 curl 的配置（从 stdin 读），不出现在进程参数里
token_cfg() {
  # $1：data-urlencode（表单编码）或 form-string（multipart）
  printf '%s = "access_token=%s"\n' "$1" "$GITEE_TOKEN"
}

echo "+ POST $GITEE_API/releases  tag_name=$TAG name=\"$TITLE\" target_commitish=$GITEE_BRANCH prerelease=false"
if [[ $DRY == 1 ]]; then
  RID="<发行版 id>"
else
  RESP="$(token_cfg data-urlencode | curl -sS --fail-with-body -K - \
    --data-urlencode "tag_name=$TAG" \
    --data-urlencode "name=$TITLE" \
    --data-urlencode "body=$NOTES" \
    --data-urlencode "target_commitish=$GITEE_BRANCH" \
    --data-urlencode "prerelease=false" \
    "$GITEE_API/releases")" || { echo "创建 Gitee 发行版失败：$RESP" >&2; exit 1; }
  RID="$(printf '%s' "$RESP" | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')" \
    || { echo "Gitee 返回里没有发行版 id：$RESP" >&2; exit 1; }
  echo "  发行版 id $RID"
fi

for f in "${DMGS[@]}"; do
  echo "+ POST $GITEE_API/releases/$RID/attach_files  file=@$f"
  if [[ $DRY == 0 ]]; then
    token_cfg form-string | curl -sS --fail-with-body -K - -o /dev/null \
      -F "file=@$f" \
      "$GITEE_API/releases/$RID/attach_files" \
      || { echo "上传 $(basename "$f") 到 Gitee 失败" >&2; exit 1; }
  fi
done

echo
echo "完成。Gitee 附件总量上限 1 GB，记得定期删除旧版本的安装包（建议只保留最近 10 个版本）。"
