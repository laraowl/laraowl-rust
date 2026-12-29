"""Read cargo metadata --locked --format-version 1 --filter-platform TARGET from stdin."""
import sys,json
data=json.load(sys.stdin)
nodes={n['id']: n for n in data['resolve']['nodes']}
root=data['resolve']['root']
if not root: sys.exit('Select the application with --manifest-path')
def normal(pid):
 return {dep['pkg'] for dep in nodes[pid]['deps'] if any(k['kind'] is None for k in dep['dep_kinds'])}
todo=[root]
seen=set()
while todo:
 pid=todo.pop()
 if pid not in seen:
  seen.add(pid)
  todo.extend(normal(pid)-seen)
direct=normal(root)
rows=sorted([p['name'],p['version'],'direct' if p['id'] in direct else 'transitive'] for p in data['packages'] if p['id'] in seen and p['source']=='registry+https://github.com/rust-lang/crates.io-index')
if len(rows)>998: sys.exit('Inventory too large')
print(json.dumps(rows))
