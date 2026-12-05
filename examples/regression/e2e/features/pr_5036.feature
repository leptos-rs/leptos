@check_pr_5036
Feature: Check that PR 5036 does not regress

	Scenario: A link clicked after Back and Forward updates the address bar
		Given I see the app
		And I can access regression test 5036
		When I select the link list
		And I wait 200ms
		And I select the link detail
		And I wait 200ms
		And I press the back button
		And I wait 200ms
		And I press the forward button
		And I wait 200ms
		And I select the link list
		And I wait 200ms
		Then I see the path is /5036/list

	Scenario: query_signal does not add the router base twice
		Given I load the path /5036/base/page
		When I wait 500ms
		And I click the button count_one
		And I wait 200ms
		Then I see the path is /5036/base/page
		And I see count has the text 1

	Scenario: query_signal still navigates when its effect runs twice in a frame
		Given I see the app
		And I can access regression test 5036
		When I select the link query
		And I wait 200ms
		And I click the button twice
		And I wait 200ms
		Then I see page_in_url has the text 2
