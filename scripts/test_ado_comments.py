"""Run the Azure PR comment and gate steps with a local stand-in for curl."""

import contextlib
import io
import json
from pathlib import Path
import tempfile
import unittest

from run_ado_template import Agent, parameters, render

try:
    import yaml
except ImportError:
    yaml = None  # The Action workflow installs PyYAML on both agent platforms.


# Replace curl only. The rendered Bash, jq, variable expansion and conditions
# are the ones used by the template. Never make a request from these tests.
FAKE_API = r"""
curl() {
    local method=GET file="" url=""
    read -r header
    [ "$header" = "Authorization: Bearer fake-job-token" ] || return 22
    while [ "$#" -gt 0 ]; do
        case "$1" in
            --request) shift; method=$1 ;;
            --data-binary) shift; file=${1#@} ;;
            https://*) url=$1 ;;
        esac
        shift
    done
    echo "$method $url" >> requests
    case "$url" in
        */_apis/connectionData) echo '{"authenticatedUser":{"id":"build-service"}}' ;;
        *) if [ "$method" = GET ]; then
               cat threads.json
           else
               cat "$file" > payload.json
               [ ! -f denied ] || return 22
               echo '{"id":123}'
           fi ;;
    esac
}
"""
THREADS = "https://dev.azure.com/org/project/_apis/git/repositories/repo/pullRequests/17/threads"
SUMMARY = '### ripbi scan\n\n| Measure | Uses |\n|---|---|\n| `[A "quote" | ø]` | sort |\n'


@unittest.skipUnless(yaml, "requires PyYAML, installed by the Action workflow")
class CommentTests(unittest.TestCase):
    def setUp(self):
        template = Path(__file__).resolve().parents[1] / "templates/ripbi-scan.yml"
        self.template = yaml.safe_load(template.read_text(encoding="utf-8"))
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        summary = self.root / "scan summary.md"
        summary.write_text(SUMMARY, encoding="utf-8", newline="")
        self.variables = {
            "Build.Reason": "PullRequest",
            "Build.Repository.Provider": "TfsGit",
            "Build.Repository.ID": "repo",
            "System.PullRequest.PullRequestId": "17",
            "System.CollectionUri": "https://dev.azure.com/org/",
            "System.TeamProjectId": "project",
            "System.DefinitionId": "21",
            "System.AccessToken": "fake-job-token",
            "sales.markdownFile": str(summary),
            "sales.verdict": "pass",
        }
        self.requests = self.root / "requests"
        self.payload = self.root / "payload.json"
        self.threads = self.root / "threads.json"
        self.threads.write_text('{"value":[]}')

    def run_steps(self, path="Sales Project.pbip", **variables):
        params = parameters(self.template, {"comment": "true", "name": "sales", "path": path})
        steps = render(self.template["steps"], params)
        comment = next(s for s in steps if s.get("displayName") == "ripbi – comment on pull request")
        comment["bash"] = FAKE_API + comment["bash"]
        agent = Agent({**self.variables, **variables}, self.root)
        log = io.StringIO()
        with contextlib.redirect_stdout(log):
            agent.run([comment, steps[-1]])
        self.assertNotIn("fake-job-token", log.getvalue())
        return agent

    def test_comments_are_opt_in(self):
        steps = render(self.template["steps"], parameters(self.template, {}))
        self.assertFalse(any("comment" in step["displayName"] for step in steps))

    def test_create_then_update_only_our_comment_and_preserve_failing_gate(self):
        agent = self.run_steps(**{"sales.verdict": "fail"})
        self.assertEqual(agent.status, "Failed")
        self.assertEqual(self.requests.read_text().splitlines()[-2:],
                         [f"GET {THREADS}?api-version=7.1", f"POST {THREADS}?api-version=7.1"])
        thread = json.loads(self.payload.read_text(encoding="utf-8"))
        self.assertEqual(thread["status"], "closed")
        content = thread["comments"][0]["content"]
        marker, summary = content.split("\n", 1)
        self.assertEqual(summary, SUMMARY)

        def reply(thread_id, author="build-service", **extra):
            return {"id": thread_id, "comments": [
                {"id": 3, "parentCommentId": 0, "author": {"id": author}, "content": content, **extra}
            ]}

        self.threads.write_text(json.dumps({"value": [
            reply(1, "reviewer"), reply(2, isDeleted=True), reply(3, parentCommentId=1),
            reply(4, content="another scan"), reply(5),
        ]}))
        Path(self.variables["sales.markdownFile"]).write_text("New summary")
        self.assertEqual(self.run_steps().status, "Succeeded")
        self.assertEqual(self.requests.read_text().splitlines()[-1],
                         f"PATCH {THREADS}/5/comments/3?api-version=7.1")
        self.assertEqual(json.loads(self.payload.read_text()), {"content": marker + "\nNew summary"})
        self.run_steps(path="Other.pbip")
        self.assertEqual(self.requests.read_text().splitlines()[-1], f"POST {THREADS}?api-version=7.1")

    def test_no_requests_outside_eligible_azure_pr_scans(self):
        for variable, value in [("Build.Reason", "Manual"), ("Build.Repository.Provider", "GitHub"),
                                ("System.PullRequest.IsFork", "True"), ("sales.markdownFile", "")]:
            with self.subTest(variable=variable):
                agent = self.run_steps(**{variable: value})
                self.assertEqual(agent.steps[0]["result"], "Skipped")
                self.assertFalse(self.requests.exists())

    def test_missing_token_or_pr_id_warns_without_contacting_azure(self):
        for variable in ["System.AccessToken", "System.PullRequest.PullRequestId"]:
            with self.subTest(variable=variable):
                agent = self.run_steps(**{variable: ""})
                self.assertEqual(agent.status, "Succeeded")
                self.assertEqual(agent.issues[0]["type"], "warning")
                self.assertFalse(self.requests.exists())

    def test_bad_thread_list_never_creates_a_duplicate(self):
        self.threads.write_text('{"message":"access denied"}')
        agent = self.run_steps()
        self.assertEqual(agent.status, "Succeeded")
        self.assertEqual(agent.issues[0]["type"], "warning")
        self.assertFalse(self.payload.exists())

    def test_write_denied_warns_without_changing_the_gate(self):
        (self.root / "denied").touch()
        agent = self.run_steps()
        self.assertEqual(agent.status, "Succeeded")
        self.assertEqual(agent.issues[0]["type"], "warning")
        self.assertIn("Contribute to pull requests", agent.issues[0]["message"])


if __name__ == "__main__":
    unittest.main()
