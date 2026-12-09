/* Quiz sin dependencias.
 * Uso en la lección:
 *   <link rel="stylesheet" href="../assets/curso.css">
 *   <div class="quiz" data-answer="2">            (data-answer = número de la opción correcta, empieza en 1)
 *     <p class="q">¿Qué hace el parser?</p>
 *     <button>Opción 1</button>
 *     <button>Opción 2</button>
 *     <p class="expl" hidden>Explicación que se muestra al responder.</p>
 *   </div>
 *   <div class="quiz-score"></div>                (opcional: aquí sale el puntaje)
 *   <script src="../assets/quiz.js"></script>
 * Se usa con teclado: Tab para moverte, Enter o Espacio para responder.
 */
(function () {
  var quizzes = document.querySelectorAll(".quiz");
  var done = 0, good = 0;
  quizzes.forEach(function (quiz) {
    var answer = Number(quiz.dataset.answer);
    var buttons = quiz.querySelectorAll("button");
    var expl = quiz.querySelector(".expl");
    buttons.forEach(function (btn, i) {
      btn.addEventListener("click", function () {
        buttons.forEach(function (b) { b.disabled = true; });
        var right = i + 1 === answer;
        btn.classList.add(right ? "ok" : "mal");
        if (!right && buttons[answer - 1]) buttons[answer - 1].classList.add("ok");
        if (expl) {
          expl.hidden = false;
          expl.setAttribute("role", "status");
          expl.prepend(right ? "Correcto. " : "Incorrecto. ");
        }
        done++; if (right) good++;
        if (done === quizzes.length) {
          var el = document.querySelector(".quiz-score") || quiz.insertAdjacentElement("afterend", Object.assign(document.createElement("div"), { className: "quiz-score" }));
          el.setAttribute("role", "status");
          el.textContent = "Puntaje: " + good + " de " + quizzes.length;
        }
      });
    });
  });
})();
