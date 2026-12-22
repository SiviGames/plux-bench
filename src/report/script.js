// Bare numbers for now; the graphs come next.
const data = JSON.parse(document.getElementById("data").textContent);
document.getElementById("out").textContent = JSON.stringify(data.stats, null, 2);
