(() => {
    const status = document.getElementById("console-action-status");
    if (!status) return;

    const actions = "button[hx-post]";
    const polls = new Set();
    let running = false;

    function show(state, message) {
        status.dataset.state = state;
        status.textContent = message;
    }

    function failure(xhr) {
        if (xhr.status === 0) return "No response. Check the basin before retrying.";
        if (xhr.getResponseHeader("Content-Type")?.includes("json")) {
            try {
                const problem = JSON.parse(xhr.responseText);
                if (typeof problem.detail === "string") return problem.detail;
            } catch {
                // Use the HTTP status when the response has no problem details.
            }
        }
        return `The server returned HTTP ${xhr.status}.`;
    }

    document.body.addEventListener("htmx:beforeRequest", (event) => {
        const { elt, xhr } = event.detail;
        const action = elt.matches(actions);
        if (!action && !elt.matches("[hx-get]")) return;

        if (running) {
            event.preventDefault();
            return;
        }

        if (!action) {
            polls.add(xhr);
            xhr.addEventListener("loadend", () => polls.delete(xhr), { once: true });
            return;
        }

        running = true;
        const label = elt.textContent.trim();
        const enabled = document.querySelectorAll(`${actions}:enabled`);
        show("pending", `Running “${label}”…`);
        elt.setAttribute("aria-busy", "true");
        for (const button of enabled) button.disabled = true;
        for (const poll of polls) poll.abort();

        xhr.addEventListener("loadend", () => {
            running = false;
            elt.removeAttribute("aria-busy");
            for (const button of enabled) button.disabled = false;
            if (xhr.status < 200 || xhr.status >= 300) {
                show("error", `“${label}” failed. ${failure(xhr)}`);
                return;
            }
            const warning = xhr.getResponseHeader("X-Watershed-Action-Warning");
            if (warning) {
                show("warning", `“${label}” finished with a warning. ${warning}`);
            } else {
                show("success", `“${label}” completed.`);
            }
        }, { once: true });
    });
})();
