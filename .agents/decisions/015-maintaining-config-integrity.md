# ADR-015: Maintaining config integrity
When creating, updating, or removing any config, carefully check and
update every reference to that config across context.md, all crates,
and documentation -- in-code comments and documentation files alike.
This includes all code, test cases, config templates, etc.

Start by searching for existing use cases of current config keys, and then ensure
that the updates (addition, alteration, or deletion) reflects in all places.
