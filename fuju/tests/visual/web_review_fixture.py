"""Serve deterministic PR reads over the browser's existing host protocol.

Only the linked fixture PR is simulated. Sign-in, session subscriptions, journals,
and folder data still use the actual headless server on the loopback interface.
"""
import hashlib
import json


HEAD = 'd' * 40
BASE = 'b' * 40
KEY = {'host':'code.example.invalid', 'repository':'fixture/field-notes', 'number':17}
PATCH = '@@ -1 +1,2 @@\n-export const notebooks = [];\n+export const notebooks = ["Field Notes"];\n+export const searchable = true;'
CAPABILITIES = dict.fromkeys(('reply resolve reactions labels request_changes draft reopen auto_merge '
                              'update_branch update_merge revert host_viewed_marks merge_message').split(), True)
REVIEWER = {'id':'reader-12', 'login':'field-reader', 'kind':'user'}
LABEL = {'id':'label-01', 'name':'notebooks', 'color':'389c72', 'description':'Notebook indexing'}


def comment(identifier, login, body):
    return dict(id=identifier, author=dict(login=login, avatar_url=None), body=body,
                created_at='2024-01-01T10:00:00Z', edited_at=None, url=None, review_state=None,
                reactions=[], viewer_can_update=True, viewer_can_react=True)


def review_read(operation):
    if operation == 'files':
        entry = dict(path='search.ts', previous_path=None, kind='modify', additions=2, deletions=1,
                     patch=dict(type='hunks', content=PATCH), url=None)
        return dict(base=BASE, head=HEAD, files=[entry], next_cursor=None, complete=True, changed_files=1)
    if operation == 'conversation':
        return dict(description=comment('pr-17', 'notebook-editor', 'Make notebook titles searchable.'),
                    comments=[comment('note-11', 'field-reader', 'The notebook index looks good.')],
                    threads=[], complete=True, account='fixture-reviewer', labels=[LABEL], reviewers=[],
                    capabilities=CAPABILITIES,
                    permissions=dict(update=True, verdicts=['comment','approve','request_changes'],
                                     label=True, request_reviewers=True))
    if operation == 'action_state':
        return dict(head=HEAD, merge_state='clean', behind_by=0, merge_queue=False, merge_methods=['merge','squash'],
                    auto_merge_allowed=True, auto_merge=None, queued=False, queue_position=None, failing_checks=[],
                    pending_checks=0, can_update=True, can_update_branch=True, can_merge=True, capabilities=CAPABILITIES)
    if operation == 'viewed_files':
        return dict(files=[], complete=True)
    if operation == 'label_candidates':
        return dict(labels=[dict(LABEL, applied=True), dict(id='label-02', name='documentation', color='3973aa',
                                                           description='Docs and guides', applied=False)], complete=True)
    if operation == 'reviewer_candidates':
        return dict(reviewers=[dict(reviewer=REVIEWER, name='Field Reader', avatar_url=None, requested=False)],
                    complete=True)
    if operation == 'file_text':
        return dict(type='text', content='export const notebooks = ["Field Notes"];\nexport const searchable = true;')
    raise LookupError(operation)


def fingerprint():
    operations = ('files', 'conversation', 'action_state', 'viewed_files', 'label_candidates',
                  'reviewer_candidates', 'file_text')
    data = {'key': KEY, 'responses': {name: review_read(name) for name in operations}}
    return hashlib.sha256(json.dumps(data, sort_keys=True).encode()).hexdigest()


class ReviewFixture:
    def __init__(self, page):
        self.reads = []
        page.route_web_socket('**/ws', self.connect)

    def connect(self, client):
        server = client.connect_to_server()

        def on_client(raw):
            message = json.loads(raw)
            request = message.get('payload', {})
            query = request.get('content', {})
            if request.get('type') == 'query' and query.get('type') == 'pull_request':
                data = query['content']
                if data.get('key') == KEY:
                    operation = data['read']['type']
                    response = dict(type=operation, content=review_read(operation))
                    body = dict(type='pull_request', content=dict(response=response, fresh_for=60))
                    client.send(json.dumps(dict(type='query_result', content=dict(id=message['id'], result={'Ok':body}))))
                    self.reads.append(operation)
                    return
            server.send(raw)

        client.on_message(on_client)
        server.on_message(client.send)
