// Démo de la page : arrêter un serveur le retire de la liste. Tout reste dans la page.
const demo = document.querySelector(".demo");
const list = demo.querySelector(".rows");
const text = demo.dataset;
const title = demo.querySelector("[data-count]");
const status = demo.querySelector(".status");
const empty = demo.querySelector(".empty");
const initial = [...list.querySelectorAll(".server")];
const copies = initial.map((row) => row.cloneNode(true));

const say = (message) => (status.textContent = message);

function count() {
	const n = list.querySelectorAll(".server:not(.stopping)").length;
	title.textContent = n === 0 ? text.none : n === 1 ? text.one : text.many.replace("%", n);
	return n;
}

function stop(row) {
	row.classList.add("stopping");
	const wait = document.createElement("span");
	wait.className = "wait";
	wait.textContent = text.stopping;
	row.querySelectorAll("button, .address").forEach((el) => el.remove());
	row.append(wait);
	const left = count();
	setTimeout(() => {
		const next = row.nextElementSibling ?? row.previousElementSibling;
		row.remove();
		if (!list.querySelector(".server")) {
			empty.hidden = false;
			empty.querySelector("button").focus({ preventScroll: true });
		} else {
			next?.querySelector(".stop")?.focus({ preventScroll: true });
		}
		say(text.stopped.replace("%", row.dataset.name));
	}, 700);
	return left;
}

demo.addEventListener("click", (event) => {
	const button = event.target.closest("button");
	if (!button) return;
	const row = button.closest(".server");
	if (button.classList.contains("stop")) stop(row);
	if (button.classList.contains("open")) say(text.opened.replace("%", button.textContent.trim()));
	if (button.classList.contains("restart")) {
		list.replaceChildren(...copies.map((c) => c.cloneNode(true)));
		empty.hidden = true;
		count();
		say(text.hint);
		list.querySelector(".stop").focus({ preventScroll: true });
	}
});

const copy = document.querySelector("[data-copy]");
copy.addEventListener("click", async () => {
	const label = copy.textContent;
	try {
		await navigator.clipboard.writeText(document.querySelector("#command").textContent);
		copy.textContent = copy.dataset.copy;
	} catch {
		getSelection().selectAllChildren(document.querySelector("#command"));
		return;
	}
	setTimeout(() => (copy.textContent = label), 2000);
});
