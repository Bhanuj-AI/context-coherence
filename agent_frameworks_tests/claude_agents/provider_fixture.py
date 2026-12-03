"""Loopback Messages API double for actual SDK + CLI runtime tests."""
import json
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from threading import Thread

class Provider:
    def __init__(self):
        self.requests = []
        self.answer = 'synthetic runtime output'
        owner = self
        class Handler(BaseHTTPRequestHandler):
            def log_message(self,*args): pass
            def do_POST(self):
                body = json.loads(self.rfile.read(int(self.headers.get('Content-Length',0))) or b'{}')
                # Only synthetic fixture bodies are inspected; never headers or keys.
                owner.requests.append({'path':self.path,'tools':body.get('tools',[]),
                    'system':body.get('system',[]),'messages':body.get('messages',[])})
                if 'count_tokens' in self.path:
                    data = json.dumps({'input_tokens':20}).encode()
                    self.send_response(200);self.send_header('Content-Type','application/json');self.end_headers();self.wfile.write(data);return
                if getattr(owner,'barrier',None):owner.barrier.wait(15)
                if getattr(owner,'entered',None):owner.entered.set()
                if getattr(owner,'release',None):owner.release.wait(30)
                text = owner.answer
                tool = getattr(owner, 'tool_input', None)
                msg = {'id':'msg_fixture','type':'message','role':'assistant','model':body.get('model'),
                       'content':[{'type':'text','text':text}],'stop_reason':'end_turn','stop_sequence':None,
                       'usage':{'input_tokens':20,'output_tokens':5}}
                if tool:
                    msg['content']=[{'type':'tool_use','id':'call_fixture','name':'Bash','input':tool}]
                    msg['stop_reason']='tool_use'
                self.send_response(200)
                self.send_header('Content-Type','text/event-stream' if body.get('stream') else 'application/json')
                self.end_headers()
                if body.get('stream'):
                    events = [('message_start',{'type':'message_start','message':{**msg,'content':[],'stop_reason':None}}),
                        ('content_block_start',{'type':'content_block_start','index':0,'content_block':{'type':'text','text':''}}),
                        ('content_block_delta',{'type':'content_block_delta','index':0,'delta':{'type':'text_delta','text':text}}),
                        ('content_block_stop',{'type':'content_block_stop','index':0}),
                        ('message_delta',{'type':'message_delta','delta':{'stop_reason':'end_turn','stop_sequence':None},'usage':{'output_tokens':5}}),
                        ('message_stop',{'type':'message_stop'})]
                    if tool:
                        events[1] = ('content_block_start',{'type':'content_block_start','index':0,'content_block':{'type':'tool_use','id':'call_fixture','name':'Bash','input':{}}})
                        events[2] = ('content_block_delta',{'type':'content_block_delta','index':0,'delta':{'type':'input_json_delta','partial_json':json.dumps(tool)}})
                        events[4][1]['delta']['stop_reason']='tool_use'
                    for name,data in events:self.wfile.write(f'event: {name}\ndata: {json.dumps(data)}\n\n'.encode())
                else:self.wfile.write(json.dumps(msg).encode())
        self.server = ThreadingHTTPServer(('127.0.0.1',0),Handler)
        self.thread = Thread(target=self.server.serve_forever,daemon=True)
    @property
    def url(self):return f'http://127.0.0.1:{self.server.server_port}'
    def __enter__(self):self.thread.start();return self
    def __exit__(self,*args):self.server.shutdown();self.server.server_close();self.thread.join()
