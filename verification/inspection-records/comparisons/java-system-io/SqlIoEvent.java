import jdk.jfr.Category;
import jdk.jfr.Event;
import jdk.jfr.Label;
import jdk.jfr.Name;
import jdk.jfr.StackTrace;

@Name("qi.SqlIoStage")
@Label("Qi SQLite diagnostic stage")
@Category({"Qi", "Storage"})
@StackTrace(false)
final class SqlIoEvent extends Event {
    String phase;
    String detail;
    String caseId;
    double measuredWallMs;
    double measuredThreadCpuMs;

    static SqlIoEvent start(String phase, String detail, String caseId) {
        if (!Boolean.getBoolean("qi.system.io.recording")) return null;
        if (!(phase.equals("sqlite.exec") || phase.equals("jdbc.connect")
                || phase.equals("store.open") || phase.startsWith("case.")
                || phase.equals("jvm.jdbc_class_initialization") || phase.equals("prefix"))) return null;
        SqlIoEvent event = new SqlIoEvent();
        event.phase = phase;
        event.detail = detail;
        event.caseId = caseId;
        event.begin();
        return event;
    }

    static void finish(SqlIoEvent event, double wallMs, double cpuMs) {
        if (event == null) return;
        event.end();
        event.measuredWallMs = wallMs;
        event.measuredThreadCpuMs = cpuMs;
        event.commit();
    }
}
