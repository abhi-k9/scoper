vim.opt.runtimepath:prepend(arg[1])
vim.opt.runtimepath:prepend(arg[3])
local native = require("scoper.native").load(arg[4])
local requests = vim.json.decode(table.concat(vim.fn.readfile(arg[2]), "\n"))
local scope, answers = require("scoper.scope"), {}
local held
for i, req in ipairs(requests) do
  local snapshot, paths = req.input.snapshot, req.input.paths
  local query = scope.query(snapshot.definition, req.project_root, snapshot.enabled)
  if req.op == "scope.query" then
    answers[i] = { roots = query.roots or vim.NIL, restricted = query.restricted,
      excludes = query.excludes, missing = query.missing }
  else
    local directory = req.op == "scope.excluded_directory"
    local match = directory and scope.excluded_directory_matcher(snapshot.definition, req.project_root, snapshot.enabled)
      or query.matches
    local other = native(req.project_root, snapshot)
    local predicate = directory and other.excluded_directory or other.matches
    local expected = {}
    for j, path in ipairs(paths) do
      expected[j] = match(path)
      assert(expected[j] == predicate(path), vim.inspect({ req = req, path = path, expected = expected[j] }))
    end
    answers[i] = { matches = expected }
    if snapshot.enabled and not directory and not held and #snapshot.definition.include > 0 then
      held = function()
        for j, path in ipairs(paths) do assert(predicate(path) == expected[j]) end
      end
    end
  end
end
collectgarbage()
assert(held)()
io.write(vim.json.encode(answers))
