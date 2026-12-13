import haxe.macro.Context;
import haxe.macro.Expr;

/** Exposes the Scaleform root API fields that Aircraft Tools calls from Rust. */
class HudBuild {
	public static macro function rootFields():Array<Field> {
		var fields = Context.getBuildFields();
		for (name in ["setFlight", "setClimb", "setEngines", "setVisible", "setLayout"])
			fields.push({name: name, access: [APublic], kind: FVar(macro :Dynamic), pos: Context.currentPos()});
		return fields;
	}
}
