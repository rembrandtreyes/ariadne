// One vocabulary for the whole dashboard. Each term answers, in order:
//   what it is (plain words, for someone new), how it is computed (precise, for someone reviewing),
//   what to do about it, and which MCP tool gives an agent the same data.
export const GLOSSARY = {
  callers: {
    term: 'Callers',
    what: 'Code elsewhere that calls this. The more callers, the further a change here travels.',
    how: 'Counted from resolved calls in the index. For a file: calls that come from other files. For a function: the distinct functions that call it.',
    act: 'Many callers is not bad by itself. It means changes here need care and tests.',
    tool: 'get_dependents',
  },
  calls: {
    term: 'Calls',
    what: 'How many other functions this one calls.',
    how: 'Distinct resolved callees of this symbol.',
    act: 'A function that calls a lot of things depends on a lot of things. It breaks when they change.',
    tool: 'get_dependencies',
  },
  blast: {
    term: 'Blast radius',
    what: 'Everything that could be affected if this changes: its callers, their callers, and so on.',
    how: 'Walks the call graph backward from the symbol, up to 4 hops. Hop 1 is direct callers. Production and test code are counted separately.',
    act: 'Check the production count before you change something. Plan a change lists the order to edit and the tests to run.',
    tool: 'blast_radius',
  },
  commits: {
    term: 'Commits',
    what: 'How many commits touched this file in the git history. Code that changes often is where bugs tend to appear.',
    how: 'Distinct commits from git log that modified the file, over the history Ariadne indexed.',
    act: 'Frequent changes plus many callers is the riskiest combination. See Risk score.',
    tool: 'get_symbol_history',
  },
  risk: {
    term: 'Risk score',
    what: 'How risky a file is to change, from 0 to 1. It is high when a file both changes often and has many callers.',
    how: 'risk = (commits ÷ most commits of any file) × √(production callers ÷ most callers of any file). Production files only.',
    act: 'At 0.4 or more a file is a hotspot. Keep changes there small, well tested and reviewed.',
    tool: 'compute_file_risk',
  },
  hotspot: {
    term: 'Hotspot',
    what: 'A file with a risk score of 0.4 or more: edited often and called widely.',
    how: 'Files above the risk threshold, ranked by risk.',
    act: 'Hotspots are where refactoring pays off most, and where new bugs are most expensive.',
    tool: 'get_complexity_hotspots',
  },
  layer: {
    term: 'Layer',
    what: 'Modules are stacked so calls flow downward. The bottom layer (Foundation) is used by everything above it. The top layer is where execution starts.',
    how: "Each module's layer is the length of the longest chain of modules it calls. Only links with two or more calls count. Modules that call each other share a layer.",
    act: 'Calls that go up or sideways break the layering. They often point to a function in the wrong module.',
    tool: 'get_boundaries',
  },
  cycle: {
    term: 'Cycle',
    what: 'Two or more modules or functions that call each other. Code in a cycle cannot be changed, tested or reused in isolation.',
    how: 'Strongly connected components of the call graph.',
    act: 'Break a module cycle by moving the shared code down a layer, or by inverting one dependency.',
    tool: 'detect_cycles',
  },
  against: {
    term: 'Against the layers',
    what: 'A call from a lower layer up, or sideways within a layer. Usually just a call or two.',
    how: 'Module edges whose target sits on the same layer or a higher one, and which are not part of a cycle.',
    act: 'Look at the few calls involved. Moving one function often fixes it.',
    tool: 'get_boundaries',
  },
  unreachable: {
    term: 'Unreachable code',
    what: 'Functions that nothing calls and that are not entry points.',
    how: 'Symbols with no resolved callers that are not exported entry points, tests, or framework callbacks.',
    act: 'Often safe to delete. First check for dynamic use: reflection, callbacks registered by name, FFI, or public API used by other repositories.',
    tool: 'find_dead_code',
  },
  scope: {
    term: 'Production vs tests',
    what: 'Production counts only the code you ship. With tests also counts test code. Test fixtures (sample projects used by tests) are always hidden.',
    how: 'Files under tests/, spec/ or __tests__, files named like *_test.* or *.spec.*, and files made mostly of test functions count as tests.',
    act: 'Use Production to judge real-world risk. Use With tests to see which tests cover something.',
    tool: null,
  },
  resolution: {
    term: 'Calls resolved',
    what: 'The share of calls Ariadne could link to the exact function they reach.',
    how: 'Resolved calls ÷ all call sites. Calls into libraries, the standard library, and dynamic dispatch usually stay unresolved.',
    act: 'Unresolved calls are left out of callers and blast radius. A low rate means those numbers are lower bounds.',
    tool: 'get_codebase_health',
  },
  cochange: {
    term: 'Co-change',
    what: 'Files that tend to change in the same commits.',
    how: 'Pairs of files that appear together in commits. Strength = shared commits ÷ commits of the busier file.',
    act: 'A strong pair with no calls between them can mean hidden coupling, such as a shared format or copy-pasted logic.',
    tool: 'get_coupling',
  },
  god: {
    term: 'God object',
    what: 'A function or type that a very large part of the code depends on.',
    how: 'Symbols with the highest number of callers.',
    act: 'Changes to it are expensive. Consider narrowing what callers need, for example with a smaller interface.',
    tool: 'get_god_objects',
  },
  editorder: {
    term: 'Edit order',
    what: 'The order to update code when you change a function: the things it depends on first, then their callers.',
    how: 'Callers of the changed symbol, sorted by distance from it. Test functions are listed separately.',
    act: 'Follow the order and re-run the listed tests at the end.',
    tool: 'propose_edit_plan',
  },
  flow: {
    term: 'Execution flow',
    what: 'A path from an entry point, such as main or a request handler, through the code. It shows which features run through a function.',
    how: 'Calls traced forward from each detected entry point, grouped by depth.',
    act: 'If a flow passes through your change, test that feature end to end.',
    tool: 'get_execution_flows',
  },
  module: {
    term: 'Module',
    what: 'A top-level folder of your source tree. src/db becomes db. Files are grouped into modules to draw the map.',
    how: 'The first folder under src, lib, app, pkg or internal. Otherwise the first folder of the path.',
    act: 'Select a module on the map to see what it uses and what uses it.',
    tool: 'get_boundaries',
  },
};

GLOSSARY.thread = {
  term: 'Thread',
  what: 'Every place you open is added here as a knot, so you can step back through your investigation.',
  how: 'Kept for this browser tab only. Revisiting a place moves it to the end.',
  act: 'Copy for agent turns the whole thread, with the key numbers for each stop, into Markdown you can paste into an AI assistant.',
  tool: null,
};

export const GLOSSARY_ORDER = ['thread', 'module', 'layer', 'callers', 'calls', 'blast', 'commits', 'risk', 'hotspot', 'cycle', 'against', 'unreachable', 'scope', 'resolution', 'cochange', 'god', 'editorder', 'flow'];
