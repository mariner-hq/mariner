#!/bin/bash
set -e

echo ""
echo "=== Critic: checking diff against conventions (DeepSeek) ==="
echo ""
echo "Note: single classification call to deepseek-v4-flash, not an"
echo "agentic session."
echo ""

if [ -z "$DEEPSEEK_API_KEY" ]; then
  echo "FAIL - DEEPSEEK_API_KEY not set"
  exit 1
fi

DIFF=$(git diff)

if [ -z "$DIFF" ]; then
  DIFF=$(git diff HEAD~1)
fi

if [ -z "$DIFF" ]; then
  echo "No changes to review (no uncommitted changes and no previous commit)."
  exit 0
fi

AGENTS_CONTENT=$(cat AGENTS.md)
DECISIONS_CONTENT=$(cat .agents/decisions.md)

PROMPT=$(cat <<EOF
You are a strict, terse code reviewer for the Mariner project.
Given the project conventions (AGENTS.md and decisions.md) and a git diff,
your ONLY job is to list violations of the stated conventions.

Rules for your response:
- List only actual violations, not suggestions or improvements
- Do not praise good parts
- Do not comment on style preferences not explicitly stated in the conventions
- If there are zero violations, respond with exactly the word: none
- Be terse — one line per violation maximum

Conventions:
AGENTS.md:
${AGENTS_CONTENT}

decisions.md:
${DECISIONS_CONTENT}

Diff to review:
${DIFF}
EOF
)

curl -s https://api.deepseek.com/chat/completions \
  -H "Content-Type: application/json" \
  -H "Authorization: Bearer $DEEPSEEK_API_KEY" \
  -d "$(jq -n --arg model "deepseek-v4-flash" --arg content "$PROMPT" \
    '{model: $model, messages: [{role: "user", content: $content}], stream: false}')" \
  | jq -r '.choices[0].message.content'

echo ""
echo "=== Critic check complete ==="
echo ""
