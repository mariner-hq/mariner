/** Shared cross-client theme contract (schema, limits, roles, enums).
 *
 * The JSON lives in `themes/` with the built-in packages so Rust, the web
 * client, and future clients read one file that is not owned by any one
 * surface. This module is the only web import point.
 */
import contract from "@theme-contract";

export default contract;
