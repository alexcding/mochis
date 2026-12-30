#!/usr/bin/python3
"""A pretend command-line agent, for the test that adds one. It speaks the Agent Client Protocol
and answers with the model and the thinking level it was given."""
import json
import sys

if sys.argv[1:] != ["acp"]:
    sys.exit(2)

now = {"model": "quill-mini", "thought": "low"}


def say(message):
    print(json.dumps({"jsonrpc": "2.0", **message}), flush=True)


def options():
    def choice(id, category, *values):
        return {"id": id, "name": id, "category": category, "type": "select", "currentValue": now[id],
                "options": [{"value": v, "name": v.replace("-", " ").title()} for v in values]}
    return [choice("model", "model", "quill-mini", "quill-max"), choice("thought", "thought_level", "low", "high")]


for line in sys.stdin:
    asked = json.loads(line)
    if "id" not in asked or "method" not in asked:
        continue
    about = asked.get("params", {})
    answer = {}
    if asked["method"] == "initialize":
        answer = {"protocolVersion": 1, "agentCapabilities": {}, "authMethods": []}
    elif asked["method"] == "session/new":
        answer = {"sessionId": "one", "configOptions": options()}
    elif asked["method"] == "session/set_config_option":
        now[about["configId"]] = about["value"]
        answer = {"configOptions": options()}
    elif asked["method"] == "session/prompt":
        words = {"type": "text", "text": f"{now['model']} thinking {now['thought']}"}
        say({"method": "session/update", "params": {"sessionId": about["sessionId"], "update": {"sessionUpdate": "agent_message_chunk", "content": words}}})
        answer = {"stopReason": "end_turn"}
    else:
        say({"id": asked["id"], "error": {"code": -32601, "message": "Not known"}})
        continue
    say({"id": asked["id"], "result": answer})
